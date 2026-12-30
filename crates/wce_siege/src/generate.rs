//! The generator (docs/plans/siege_ai.md, "Design"). In order:
//!
//! 1. **Perimeter.** Walls, no-go regions and the sea are a barrier; the outside is flood-filled from the map's edge. What is not reached
//!    around the main capture point is the settlement (a town without a closed ring: the barrier closed over its gaps, then with the
//!    buildings too). Its free inside and the wall pieces along it, grown outward, give the fort perimeter.
//! 2. **Free space** inside the perimeter: no no-go, building, wall or sea; slivers and tiny holes (wells, statues) removed. Its
//!    clearance (distance to the nearest obstacle) and its skeleton (thinned to lines) give the streets.
//! 3. **Nodes** on the skeleton (docs/plans/siege_ai.md, decisions of 2026-12-07): an area at each capture point (grown from the point,
//!    joined to the skeleton by a spur), on the city side of each gate, at the foot of the 15 m walls' ladders and stairs and at each
//!    dead end; an entry where a street leaves through the perimeter; an intersection where three real streets meet.
//! 4. **Regions:** the free space split between the nodes (nearest along the ground, within each node's reach). The skeleton outside every
//!    region is the streets: a piece touching two nodes is a street between them; one touching more joins each node to the nearest of the
//!    others. Regions that touch are joined by an area connection.
//! 5. **Shapes:** each node's Boundary the free ground nearer to it (well past the streets' mouths), grown onto the building faces but
//!    stopping at the no-go regions, the walls and the other nodes' ground, then capped across each street's mouth; its rectangle the
//!    largest that grows from its seed (holding its captures) on the free ground inside its Boundary; each street's line from inside one
//!    rectangle to inside the other, its two sides on the corridor's faces with a short tick into each node.
//! 6. **Walls:** the middle of the fort pieces' platforms, cut where it enters no-go.
//! 7. **Deployment** from the distance to the perimeter; **approaches** in front of the gates, then the walls, then the entries.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use crate::raster::{Grid, Mask, N4, N8, area2, dist, inside, simplify, simplify_loop};
use crate::{Deployment, Edge, EdgeKind, Input, Layout, Node, NodeKind, P, WallPiece, ZoneKind};

/// The raster's cell (scene units).
pub const CELL: f64 = 2.0;

/// The fort perimeter's distance outside the walls (CA: 10-14).
pub const PERIMETER_OUT: f64 = 12.0;

/// A wall's battlefield zone reaches this far either side of its walkway's middle (TDD's: 8 out and 21 in from the pieces' line, whose
/// walkway's middle is 5 in).
pub const WALL_ZONE_HALF: f64 = 15.0;

/// Seeds at the foot of a 15 m wall's ways up closer than this (units) give one node.
const LADDERS_APART: f64 = 30.0;

/// A big intersection: three branches or more, each going on this far (units) past the junction's open ground, this wide or more; one
/// node where junctions or other nodes are closer than `JUNCTIONS_APART`.
const BRANCH_LONG: f64 = 30.0;
const BRANCH_WIDE: f64 = 8.0;
const JUNCTIONS_APART: f64 = 30.0;

/// How far along the ground a node's Boundary reaches past its rectangle (its first one: from its centre, the half diagonal and this), before
/// it is capped at the streets' mouths (units). In open ground, where there are no faces to cap it at, this keeps the streets.
pub const BOUNDARY_MARGIN: f64 = 30.0;

/// A node's rectangle smaller than this (square units; 100 m^2, 10 by 10 m) is too small to hold a unit well: the node goes (a gate's
/// or a way up's is moved for room first; a capture's and an entry stay).
pub const MIN_NODE_AREA: f64 = 400.0;

/// Open ground (8 units wide or more) no node or street holds, this big or more (square units), gets an area node.
const OPEN_GROUND: f64 = 600.0;

/// A gate's or a way up's node too small is moved at most this far (units) for room.
const KEPT_MOVE: f64 = 40.0;

/// The rounds of shapes (open ground filled, small nodes taken out).
const MAX_ROUNDS: usize = 4;

/// A rectangle is at most this many times longer than it is wide.
pub const MAX_ASPECT: f64 = 3.0;

/// A Boundary's point this close to blocked ground (units) is on a face.
const FACE_TOUCH: f64 = 2.5;

/// A Boundary's sides off the faces are straightened within this (units).
const OPEN_TOLERANCE: f64 = 3.0;

/// A Boundary's point this close to an outline it stops at (units) is laid on it (`follow_faces`).
const FOLLOW: f64 = 3.5;

/// A node's ground is opened by this (units) before its Boundary is drawn: tendrils along the faces narrower than twice it go.
const SLIVER: f64 = 3.0;

/// A capture point this close to an outer gate's line (units) stands in its passage: on the fort piece, the gate's area behind it.
pub const IN_GATE: f64 = 12.0;

/// A point this close to a fort piece's footprint or platforms (units) is on it.
const ON_FORT: f64 = 2.0;

/// A stretch of the perimeter at most this far from a wall edge is closed by the wall (CA's perimeter: ~14 out of the wall line, ours
/// ~25); further, by a separator.
const SEPARATOR_WALL: f64 = 35.0;

/// A gate's wall line goes this far past its ends, to join the walkways either side.
const GATE_OVERLAP: f64 = 8.0;

/// Separators only where the walls run along at least this share of the perimeter (a walled town).
const SEPARATOR_MIN_WALLED: f64 = 0.3;

/// A town whose perimeter comes this close to the sea is a port.
const PORT_REACH: f64 = 40.0;

/// A port's quay entries: on streets at most this far from the water, at most this many, this far apart.
const QUAY_REACH: f64 = 30.0;
const MAX_QUAY_ENTRIES: usize = 3;
const QUAY_APART: f64 = 100.0;

/// Two nodes whose regions touch are joined by an area connection when its line is at most this long, else by a street.
pub const MAX_CONNECTION: f64 = 40.0;

/// The defender's zone: the perimeter this far in; its guerrilla-exclusion polygon this far out.
pub const DEFENDER_IN: f64 = 7.0;
pub const DEFENDER_GUERRILLA_OUT: f64 = 150.0;

/// The attacker's zone starts this far outside the perimeter (the user: about 190; CA: ~200), its guerrilla one this far.
pub const ATTACKER_OUT: f64 = 190.0;
pub const ATTACKER_GUERRILLA_OUT: f64 = 70.0;

/// The fort approach lines' middles: this far out of the perimeter (units), all of them.
const APPROACH_OUT: f64 = ATTACKER_OUT + 30.0;
const MIN_APPROACHES: usize = 3;
const MAX_APPROACHES: usize = 8;

/// Approach lines added in front of walls or streets at least this far round the town from the others (radians).
const APPROACH_APART: f64 = 0.6;

/// The defender's zone takes in the sea up to this far from the perimeter (CA's: 200-500 from the coast).
pub const DEFENDER_SEA: f64 = 400.0;

/// In a port the attacker's land stops this short of the coast, its sea this far offshore (CA's: ~20, ~150).
pub const ATTACKER_SHORE: f64 = 20.0;
pub const ATTACKER_OFFSHORE: f64 = 150.0;

/// The attacker's rectangle overhangs the map by this (CA draws past the edge; the export clips it).
pub const OVERHANG: f64 = 100.0;

/// Capture points further than this from the main one don't decide where the settlement is.
const MAX_CAPTURE_REACH: f64 = 1000.0;

/// Without capture points (`TownMarks`): the blocks within this of one are its quarter, those at least this big.
const QUARTER: f64 = 300.0;
const MIN_HOUSE_AREA: f64 = 100.0;

/// The town's ground comes within this of its gates and blocks.
const MARK_REACH: f64 = 40.0;

/// The share of its blocks' outlines a settlement's ground runs along (CA's towns without their capture points: 0.5 or more).
const ENOUGH_BLOCKS: f64 = 0.5;

/// How much more of the marks a barrier closed over wider gaps must reach to be taken over a tighter one, where none reaches enough.
const WIDER_GAIN: f64 = 0.2;

/// The share of the blocks' outlines under 0 m from which on the town stands on low ground, not at the sea (CA's ports have under 0.3).
const MAX_WET: f64 = 0.3;

/// No pocket smaller than this is a settlement's ground.
const MIN_TOWN_POCKET: f64 = 2000.0;

/// Enclosed pockets at most this far apart (a wall's thickness, a rock) are parts of one settlement.
const POCKET_GAP: f64 = 30.0;

/// A no-go region at most this big next to the settlement is one of its blocks: the perimeter goes around it.
const MAX_BLOCK_AREA: f64 = 60_000.0;

/// A gap in the settlement's outline at least this wide is a way in (an entry node where a street leaves through it).
pub const MIN_ENTRY_GAP: f64 = 20.0;

/// The settlement's barrier attempts: whether the buildings are part of it, and the radius its gaps are closed with.
const ENCLOSURES: [(bool, f64); 11] = [
    (false, 0.0),
    (false, 6.0),
    (false, 12.0),
    (false, 24.0),
    (true, 12.0),
    (true, 24.0),
    (true, 40.0),
    (true, 60.0),
    (true, 90.0),
    (true, 130.0),
    (true, 180.0),
];

/// Only the settlement's perimeter (step 1 of [`generate`]), empty when none is found: to check where it is looked for.
pub fn perimeter(input: &Input) -> Vec<P> {
    let mut out = Layout::default();
    let ground = Ground::new(input, &mut out);
    Settlement::find(input, &ground, &mut out);
    out.perimeter
}

/// The layout of a settlement, in seven steps: the ground's rasters, (1) the settlement and its perimeter, (2) the free space inside,
/// (3) the node seeds, (4) the regions and the streets between them, (5) the nodes' shapes and the edges, (6) the wall edges and the
/// ring around the town, (7) the deployment zones and the approach lines. A step that finds nothing to go on stops with a warning.
pub fn generate(input: &Input) -> Layout {
    let mut out = Layout::default();
    let (lo, hi) = input.bounds;
    if hi[0] - lo[0] < 10.0 || hi[1] - lo[1] < 10.0 {
        out.warnings.push("the map has no size".to_owned());
        return out;
    }

    let ground = Ground::new(input, &mut out);
    let Some(town) = Settlement::find(input, &ground, &mut out) else { return clean_layout(out) };
    let mut space = Space::new(&ground, &town);
    let Some(mut seeds) = node_seeds(input, &ground, &town, &mut space, &mut out) else { return clean_layout(out) };
    // The shapes in rounds: open ground no node or street holds gets an area at its middle, nodes too small to hold a unit go (but the
    // captures', the gates' and the ways up's, and the entries).
    let base = out.clone();
    let mut banned: BTreeSet<usize> = BTreeSet::new();
    for round in 0..MAX_ROUNDS {
        let owner = regions(&ground.g, &space, &seeds);
        let mut trial = base.clone();
        shapes_and_streets(input, &ground, &space, &seeds, &owner, &mut trial);
        out = trial;
        if round + 1 == MAX_ROUNDS {
            break;
        }

        let g = &ground.g;
        let area = |n: &Node| dist(n.bbox[0], n.bbox[1]) * dist(n.bbox[1], n.bbox[2]);
        let small: Vec<usize> = (0..seeds.len())
            .filter(|&i| area(&out.nodes[i]) < MIN_NODE_AREA && seeds[i].anchors.is_empty() && !seeds[i].keep)
            .filter(|&i| seeds[i].kind != NodeKind::Entry)
            .collect();
        let mut added = false;
        for cells in open_ground(g, &space, &out) {
            // Its deepest point, joined to the streets.
            let Some(&k) = cells.iter().max_by(|&&a, &&b| space.clearance[a].total_cmp(&space.clearance[b])) else { continue };
            if !banned.contains(&k) && space.join(g, k) {
                added |= push_seed(&mut seeds, g, k, NodeKind::Area, 0.0);
            }
        }

        // A gate's or a way up's node too small: moved to the widest street ground near it (where a rectangle of the least size fits),
        // once; a way up's is dropped without one.
        let mut moved = false;
        for i in 0..seeds.len() {
            if !seeds[i].keep || seeds[i].moved || area(&out.nodes[i]) >= MIN_NODE_AREA {
                continue;
            }

            let at = g.centre(seeds[i].cell);
            // Room for a square of the least area: half its side clear all round.
            let room = MIN_NODE_AREA.sqrt() / 2.0;
            let best = (0..g.len())
                .filter(|&k| space.skel[k] && space.clearance[k] >= room && dist(g.centre(k), at) <= KEPT_MOVE)
                .filter(|&k| !seeds.iter().any(|s| s.cell == k))
                .max_by(|&a, &b| space.clearance[a].total_cmp(&space.clearance[b]));
            seeds[i].moved = true;
            match best {
                Some(k) => {
                    seeds[i].cell = k;
                    moved = true;
                }
                None if !seeds[i].gate => {
                    seeds[i].keep = false;
                    moved = true;
                }
                None => {}
            }
        }

        if small.is_empty() && !added && !moved {
            break;
        }

        for &i in small.iter().rev() {
            banned.insert(seeds[i].cell);
            seeds.remove(i);
        }
    }

    wall_edges(input, &ground, &town, &mut out);

    // ---- 7. Deployment zones and approach lines.
    let g = &ground.g;
    let centre = g.centre(town.seed);
    let zones = deployment(&mut out, g, &town.region, &town.dout, &ground.sea, town.port, input.bounds, town.seed);
    approaches(&mut out, input, &ground, &town, &zones.attacker, centre);
    if town.port
        && let Some(heights) = &input.sea
    {
        let sea = &ground.sea;
        let land: Mask = sea.iter().map(|&s| !s).collect();
        let (to_land, to_sea) = (g.distance(&land), g.distance(sea));
        let lobe: Mask = (0..g.len()).map(|k| sea[k] && zones.defender[k]).collect();
        out.deployment_lines = crate::ports::deployment_lines(g, &lobe, &to_land, centre);
        (out.beaches, out.beach_approaches) = crate::ports::beaches(g, sea, &ground.nogo, &town.dout, heights, &to_sea, centre);
        if out.deployment_lines.is_empty() {
            out.warnings.push("a port without room for the defender's deployment lines at sea".to_owned());
        }
    }

    clean_layout(out)
}

/// Every outline and line of a layout made clean for the engine ([`crate::raster::clean`]): the Boundaries, the streets' sides and lines,
/// the perimeter, the deployment polygons, the separators, the walls' zones.
fn clean_layout(mut out: Layout) -> Layout {
    use crate::raster::clean;
    for n in &mut out.nodes {
        n.boundary = clean(&n.boundary, true);
    }

    for e in &mut out.edges {
        e.line = clean(&e.line, false);
        for s in &mut e.sides {
            *s = clean(s, false);
        }
    }

    out.perimeter = clean(&out.perimeter, true);
    for d in [&mut out.defender, &mut out.attacker] {
        for (_, poly) in &mut d.polygons {
            *poly = clean(poly, true);
        }
    }

    for s in &mut out.separators {
        *s = clean(s, false);
    }

    for z in &mut out.wall_zones {
        *z = clean(z, true);
    }

    out
}

/// The map's rasters `generate` works on: what blocks (no-go regions with the steep ground, buildings, fort pieces with the inner gates
/// opened, the palisade with its openings shut) and the sea.
struct Ground {
    g: Grid,
    nogo: Mask,
    buildings: Mask,

    /// Each fort piece's cells, and all of them (an inner gate's passage open); the inner gates (indices into `Input::walls`).
    wall_cells: Vec<Vec<usize>>,
    walls: Mask,
    inner: Vec<usize>,

    /// An encampment's palisade: its runs, its openings, and the cells shutting them.
    runs: Vec<crate::palisade::Run>,
    openings: Vec<crate::palisade::Opening>,
    shut: Mask,

    /// The water joined to the map's edge (none when the settlement stands in it).
    sea: Mask,
}

impl Ground {
    fn new(input: &Input, out: &mut Layout) -> Self {
        let g = Grid::new(input.bounds.0, input.bounds.1, CELL);
        let mut nogo = g.mask();
        for p in &input.nogo {
            g.fill_polygon(&mut nogo, p);
        }

        // The steep ground blocks as the no-go regions do: the streets and areas never climb a cliff the units cannot.
        for (n, s) in nogo.iter_mut().zip(even_odd(&g, &input.steep)) {
            *n |= s;
        }

        let mut buildings = g.mask();
        for p in &input.obstacles {
            g.fill_polygon(&mut buildings, p);
        }

        // Each fort piece's cells: its footprint, its outlines (thin parts, a gate's leaves, cover no cell centre) and its walkway line.
        let wall_cells: Vec<Vec<usize>> = input
            .walls
            .iter()
            .map(|w| {
                let mut m = vec![];
                // A ring of no points (the pieces' fields are public: a caller may give one) has no cells. Its platforms do not block
                // (an 8 m wall's earth bank is walked on: its body, the walkway's platforms, is in its footprint).
                for r in w.footprint.iter().filter(|r| !r.is_empty()) {
                    m.extend(g.polygon_cells(r));
                    let mut ring = r.clone();
                    ring.push(r[0]);
                    m.extend(line_cells(&g, &ring, 1.2));
                }

                m.extend(line_cells(&g, &w.walkway, 3.0));
                m
            })
            .collect();
        let mut walls = g.mask();
        for c in wall_cells.iter().flatten() {
            walls[*c] = true;
        }

        // An inner gate (a gate with the map's edge reachable from neither side: a citadel's, a second circle's) is a way through, not a
        // wall: its passage opened, the streets run through it.
        let others: Mask = (0..g.len()).map(|k| nogo[k] || input.sea.as_ref().is_some_and(|f| f.at(g.centre(k)))).collect();
        let inner = inner_gates(input, &g, &walls, &others);
        for &i in &inner {
            for c in gate_passage(&g, &input.walls[i], &wall_cells[i]) {
                walls[c] = false;
            }
        }

        // An encampment's palisade: its runs are walls; its openings are shut for the settlement's outline (their entries open them again).
        let runs = crate::palisade::runs(&input.palisade);
        let openings = crate::palisade::openings(&runs);
        for r in &runs {
            for c in line_cells(&g, &r.line(), 1.5) {
                walls[c] = true;
            }
        }

        let mut shut = g.mask();
        for o in &openings {
            for c in line_cells(&g, &[o.a, o.b], 2.5) {
                shut[c] = true;
            }
        }

        // The sea: the water joined to the map's edge (not ponds and fountains), unless the settlement is in it (a town on low ground
        // inland).
        let mut sea: Mask = match &input.sea {
            Some(f) => {
                let raw: Mask = (0..g.len()).map(|k| f.at(g.centre(k))).collect();
                g.flood(&raw, (0..g.len()).filter(|&k| g.on_border(k)))
            }
            None => g.mask(),
        };
        let wet = |p: P| g.at(p).is_some_and(|k| sea[k]);
        // (Without capture points: a gate, or more of the town's blocks than a port has in its harbour.)
        let in_it = if input.captures.is_empty() {
            let marks = TownMarks::new(input);
            let wet = marks.reached(&sea, &g);
            (!marks.gates.is_empty() && wet.gates > 0.0) || (!marks.blocks.is_empty() && wet.blocks > MAX_WET)
        } else {
            wet(settlement_seed(input)) || input.captures.iter().any(|c| wet(c.at))
        };
        if in_it {
            out.warnings.push("the settlement stands on ground under 0 m joined to the map's edge: taken as land, not sea".to_owned());
            sea = g.mask();
        }

        Self { g, nogo, buildings, wall_cells, walls, inner, runs, openings, shut, sea }
    }
}

/// The settlement: the barrier that closes around it, its inside and its region (the perimeter's), whether it is a port.
struct Settlement {
    /// The radius the barrier's gaps were closed with, what is outside it, and the seed cell inside.
    closed_r: f64,
    outside: Mask,
    seed: usize,

    /// The free inside around the seed; the region the perimeter outlines, and the distance out from it.
    interior: Mask,
    region: Mask,
    dout: Vec<f64>,
    port: bool,
}

impl Settlement {
    /// ---- 1. The settlement and its perimeter (`out.perimeter`): the first barrier that closes around the seed and every capture point
    /// near it (CA's perimeters hold all of them), else the first that closes around the seed. `None` (with a warning) without one.
    fn find(input: &Input, ground: &Ground, out: &mut Layout) -> Option<Self> {
        let Ground { g, nogo, buildings, walls, sea, shut, .. } = ground;
        let seed_point = settlement_seed(input);
        let barrier0: Mask = (0..g.len()).map(|k| walls[k] || nogo[k] || sea[k] || shut[k]).collect();
        let capture_cells: Vec<usize> =
            input.captures.iter().filter(|c| dist(c.at, seed_point) <= MAX_CAPTURE_REACH).filter_map(|c| g.at(c.at)).collect();
        let (mut found, mut fallback) = (None, None);
        // Without capture points: what marks the town, and how much of them the fallback reaches.
        let marks = input.captures.is_empty().then(|| TownMarks::new(input)).filter(|m| !m.is_empty());
        let mut held = 0.0;
        for (with_buildings, r) in ENCLOSURES {
            let raw: Mask = (0..g.len()).map(|k| barrier0[k] || (with_buildings && buildings[k])).collect();
            let barrier = g.close(&raw, r);
            let pass: Mask = barrier.iter().map(|&b| !b).collect();
            let outside = g.flood(&pass, (0..g.len()).filter(|&k| g.on_border(k)));
            if let Some(marks) = &marks {
                let Some((seed, reached)) = marked_ground(g, &raw, &outside, marks) else { continue };
                let candidate = (with_buildings, r, raw, barrier, outside, seed);
                if reached.enough() {
                    found = Some(candidate);
                    break;
                }

                if reached.score() > held + if fallback.is_some() { WIDER_GAIN } else { 0.0 } {
                    held = reached.score();
                    fallback = Some(candidate);
                }

                continue;
            }

            let Some(seed) = nearest(g, seed_point, |k| !raw[k] && !outside[k], 200.0) else { continue };

            // Every capture point next to the inside (one in a block, a building or a tower on the wall: by the open ground next to it).
            let inside = pockets(g, &raw, &outside, seed, &[]);
            let all = capture_cells.iter().all(|&c| {
                let p = g.centre(c);
                nearest(g, p, |k| inside[k], 40.0).is_some() || nearest(g, p, |k| !raw[k], 40.0).is_none()
            });
            let candidate = (with_buildings, r, raw, barrier, outside, seed);
            // Not a yard the captures stand around.
            let large = inside.iter().filter(|&&c| c).count() as f64 * g.cell * g.cell >= MIN_TOWN_POCKET;
            if all && large {
                found = Some(candidate);
                break;
            }

            fallback = fallback.or(Some(candidate));
        }

        if marks.is_some() {
            out.warnings.push(
                "the tile has no capture points: the settlement was looked for around its gates and buildings; place them and generate again"
                    .to_owned(),
            );
        }

        if found.is_none() && fallback.is_some() {
            let what = if marks.is_some() { "gates or buildings" } else { "capture points" };
            out.warnings.push(format!("some {what} stay outside the settlement's outline"));
        }

        let Some((with_buildings, closed_r, raw, _, outside, seed)) = found.or(fallback) else {
            out.warnings.push(format!(
                "no settlement found: the walls, no-go regions and buildings around {} never close, even over gaps of 360 units",
                if marks.is_some() { "the gates and buildings" } else { "the main capture point" }
            ));
            return None;
        };

        if closed_r >= MIN_ENTRY_GAP / 2.0 {
            out.warnings.push(format!(
                "the walls and no-go regions do not close around the settlement: its outline was closed over gaps up to {:.0} units{} (streets leaving there get entry nodes)",
                2.0 * closed_r, if with_buildings { " with the buildings" } else { "" },
            ));
        }

        // The free inside around the seed (the closed barrier only decides what is outside: the streets it filled are in), and what bounds
        // it: the fort pieces along it, the small no-go regions (blocks of houses) and buildings at its edge.
        let capture_at: Vec<usize> = input.captures.iter().filter_map(|c| g.at(c.at)).collect();
        let interior = pockets(g, &raw, &outside, seed, &capture_at);
        let near_interior = g.dilate(&interior, 4.0);
        let mut core = interior.clone();
        let mut bounding: Vec<Vec<usize>> = ground.wall_cells.clone();
        for p in input.nogo.iter().filter(|p| area2(p).abs() / 2.0 <= MAX_BLOCK_AREA) {
            bounding.push(g.polygon_cells(p));
        }

        if with_buildings {
            bounding.extend(input.obstacles.iter().map(|p| g.polygon_cells(p)));
        }

        for cells in &bounding {
            if cells.iter().any(|&c| near_interior[c]) {
                for &c in cells {
                    core[c] = true;
                }
            }
        }

        let region = {
            let grown = g.dilate(&core, PERIMETER_OUT);
            let filled = g.fill_holes(&grown);
            // The part around the seed.
            let (label, _) = g.components(&filled);
            let id = label[seed];
            filled.iter().enumerate().map(|(k, &s)| s && label[k] == id).collect::<Mask>()
        };

        out.perimeter = outer_loop(g, &region, 2.0);

        // A port: the town reaches the sea (a coastal town further from it is laid out as an inland one, as CA's).
        let dout = g.distance(&region);
        let port = (0..g.len()).any(|k| sea[k] && dout[k] <= PORT_REACH);
        if out.perimeter.len() < 3 {
            out.warnings.push("the settlement's outline is empty".to_owned());
            return None;
        }

        Some(Self { closed_r, outside, seed, interior, region, dout, port })
    }
}

/// ---- 2. Free space: the inside without what blocks, with its skeleton (the streets' lines) and where streets leave the town.
struct Space {
    free: Mask,

    /// Each palisade opening's entry point outside it and the ground there.
    entry_ground: Vec<(P, Vec<usize>)>,

    /// The distance to the nearest blocked cell; the cells near a way out; the free space thinned to lines, and the spurs added to it
    /// (seeds off it joined to it).
    clearance: Vec<f64>,
    near_exit: Mask,
    skel: Mask,
    spurs: Mask,
}

impl Space {
    fn new(ground: &Ground, town: &Settlement) -> Self {
        let Ground { g, nogo, buildings, walls, sea, openings, .. } = ground;
        let blocked: Mask = (0..g.len()).map(|k| nogo[k] || buildings[k] || walls[k] || sea[k]).collect();
        let mut free: Mask = (0..g.len()).map(|k| town.interior[k] && !blocked[k]).collect();
        free = g.dilate(&g.erode(&free, 3.0), 3.0).into_iter().zip(&free).map(|(a, &b)| a && b).collect();
        // Small holes (a well, a statue: a building) filled, so that the streets do not ring them; never a no-go region, a wall or the sea.
        fill_small_holes(g, &mut free, 300.0);
        for k in 0..g.len() {
            free[k] &= !(nogo[k] || walls[k] || sea[k]);
        }

        // Each palisade opening and the ground outside it (its entry's) are free, and a way out (the lines into it are kept).
        let mut entry_ground: Vec<(P, Vec<usize>)> = vec![];
        for o in openings {
            let along = [(o.b[0] - o.a[0]) / o.width.max(1e-9), (o.b[1] - o.a[1]) / o.width.max(1e-9)];
            let (across, depth) = (o.width.clamp(24.0, 32.0) / 2.0, 10.0);
            let c = [o.mid[0] + o.out[0] * (depth + 1.0), o.mid[1] + o.out[1] * (depth + 1.0)];
            let corner = |a: f64, b: f64| [c[0] + along[0] * a + o.out[0] * b, c[1] + along[1] * a + o.out[1] * b];
            let mut cells =
                g.polygon_cells(&[corner(-across, -depth), corner(across, -depth), corner(across, depth), corner(-across, depth)]);
            cells.extend(line_cells(g, &[o.a, o.b], 3.0));
            cells.extend(line_cells(g, &[[o.mid[0] - o.out[0] * 8.0, o.mid[1] - o.out[1] * 8.0], o.mid], 4.0));
            cells.retain(|&k| !blocked[k]);
            for &k in &cells {
                free[k] = true;
            }

            let outer = g.polygon_cells(&[corner(-across, -depth), corner(across, -depth), corner(across, depth), corner(-across, depth)]);
            entry_ground.push((c, outer));
        }

        keep_large_parts(g, &mut free, 1500.0, town.seed);
        let clearance = g.distance(&free.iter().map(|&s| !s).collect());

        // Where a street leaves the settlement: free cells next to the outside, in a gap the outline closed (one wide enough to walk
        // through).
        let mut exits = g.mask();
        if town.closed_r >= MIN_ENTRY_GAP / 2.0 {
            for k in 0..g.len() {
                if free[k] && N8.iter().any(|&d| g.step(k, d).is_some_and(|n| town.outside[n] && !blocked[n])) {
                    exits[k] = true;
                }
            }
        }

        for (_, outer) in &entry_ground {
            for &k in outer {
                if free[k] {
                    exits[k] = true;
                }
            }
        }

        let near_exit = g.dilate(&exits, 8.0);
        let mut skel = g.thin(&free);
        prune(g, &mut skel, &near_exit, 6);
        let spurs = g.mask();
        Self { free, entry_ground, clearance, near_exit, skel, spurs }
    }

    /// A free cell joined to the skeleton by the shortest way over the free ground (a spur). Whether it could be.
    fn join(&mut self, g: &Grid, k: usize) -> bool {
        if self.skel[k] {
            return true;
        }

        let Some(path) = bfs_path(g, k, |n| self.free[n], |n| self.skel[n]) else { return false };
        for &n in &path[..path.len() - 1] {
            self.skel[n] = true;
            self.spurs[n] = true;
        }

        true
    }
}

/// ---- 3. Node seeds: a port's quays, the palisade openings' entries, the captures (each at its own point), the gates' city sides, the
/// foot of the 15 m walls' ways up, the dead ends and exits, the big intersections. A capture's and a way up's seed is off the skeleton:
/// a spur joins it (`space.skel`, `space.spurs`). `None` (with a warning) when there is no free space inside.
fn node_seeds(input: &Input, ground: &Ground, town: &Settlement, space: &mut Space, out: &mut Layout) -> Option<Vec<Seed>> {
    let g = &ground.g;
    let mut seeds: Vec<Seed> = vec![];
    if !space.skel.contains(&true) {
        out.warnings.push("no free space inside the perimeter".to_owned());
        return None;
    }

    let skel_cells: Vec<usize> = (0..g.len()).filter(|&k| space.skel[k]).collect();
    let gates: Vec<&crate::WallPiece> = input.walls.iter().filter(|w| w.gate).collect();

    // A port's quays: entries on the waterfront inside the town (CA's walled ports have them ~16 units from the water), a few, apart.
    if town.port {
        let to_sea = g.distance(&ground.sea);
        let mut quay: Vec<usize> = skel_cells.iter().copied().filter(|&k| to_sea[k] <= QUAY_REACH).collect();
        quay.sort_by(|&a, &b| to_sea[a].total_cmp(&to_sea[b]));
        let mut placed = 0;
        for k in quay {
            if placed < MAX_QUAY_ENTRIES && push_seed(&mut seeds, g, k, NodeKind::Entry, QUAY_APART) {
                placed += 1;
            }
        }
    }

    // An entry outside each palisade opening.
    for (c, _) in space.entry_ground.clone() {
        match nearest(g, c, |k| space.skel[k], 16.0) {
            Some(k) => {
                push_seed(&mut seeds, g, k, NodeKind::Entry, 30.0);
            }
            None => {
                out.warnings.push(format!("no way through the palisade opening at ({:.0}, {:.0})", c[0], c[1]));
            }
        }
    }

    // Captures: each one inside the perimeter and not on a fort piece is an area grown from its own point (from the free ground next to
    // it when it stands on a building), so that its rectangle holds it.
    let mut captures = input.captures.clone();
    captures.sort_by_key(|c| !c.major);
    for c in &captures {
        if c.tower || !g.at(c.at).is_some_and(|k| town.region[k]) || on_fort_piece(input, c.at, &ground.inner) {
            continue;
        }

        if let Some(k) = nearest(g, c.at, |k| space.free[k], 15.0)
            && space.join(g, k)
        {
            // Its own seed, else the one next to it holds it.
            push_seed(&mut seeds, g, k, NodeKind::Area, 8.0);
            let p = g.centre(k);
            if let Some(s) = seeds.iter_mut().min_by(|a, b| dist(g.centre(a.cell), p).total_cmp(&dist(g.centre(b.cell), p))) {
                s.anchors.push(c.at);
            }
        }
    }

    // Gates: on the city side.
    for w in &gates {
        let mid = gate_middle(w);
        let Some(s) = city_side(g, town, w) else {
            out.warnings.push(format!("a gate at ({:.0}, {:.0}) has no city side inside the perimeter", mid[0], mid[1]));
            continue;
        };

        // On the street behind it, else on the free ground there joined to the streets.
        let target = [mid[0] + s[0] * 24.0, mid[1] + s[1] * 24.0];
        let on_street = nearest(g, target, |k| space.skel[k], 40.0);
        let behind = || nearest(g, target, |k| space.free[k] && town.interior[k], 24.0).filter(|&k| space.join(g, k));
        match on_street.or_else(behind) {
            Some(k) => {
                if push_seed(&mut seeds, g, k, NodeKind::Area, 25.0) {
                    let s = seeds.last_mut().expect("just pushed");
                    (s.keep, s.gate) = (true, true);
                }
            }
            None => out.warnings.push(format!("no street behind the gate at ({:.0}, {:.0})", mid[0], mid[1])),
        }
    }

    // The 15 m walls' ways up (their ladders and stairs): an area at the foot of each on the city side; close ones give one.
    for w in input.walls.iter().filter(|w| w.height >= crate::WallPiece::TALL) {
        for &p in &w.access {
            if let Some(k) = nearest(g, p, |k| space.free[k] && town.interior[k], 12.0)
                && !seeds.iter().any(|s| dist(g.centre(s.cell), g.centre(k)) < LADDERS_APART)
                && space.join(g, k)
                && push_seed(&mut seeds, g, k, NodeKind::Area, LADDERS_APART)
            {
                seeds.last_mut().expect("just pushed").keep = true;
            }
        }
    }

    // Dead ends and exits.
    let Space { skel, spurs, clearance, near_exit, .. } = &*space;
    for k in (0..g.len()).filter(|&k| skel[k] && !spurs[k]) {
        if neighbours(g, skel, k) != 1 {
            continue;
        }

        if near_exit[k] {
            // Back from the edge along the skeleton.
            let k = walk_back(g, skel, k, 6);
            push_seed(&mut seeds, g, k, NodeKind::Entry, 40.0);
        } else {
            push_seed(&mut seeds, g, k, NodeKind::Area, 40.0);
        }
    }

    // Big intersections: where three real streets meet (not spurs off a building's corner); one where junctions are close.
    for k in (0..g.len()).filter(|&k| skel[k] && !spurs[k]) {
        if crossings(g, skel, k) >= 3 && real_branches(g, skel, spurs, clearance, k) >= 3 {
            push_seed(&mut seeds, g, k, NodeKind::Intersection, JUNCTIONS_APART);
        }
    }

    Some(seeds)
}

/// Whether a point stands on a fort piece: on its footprint (or within `ON_FORT` of it), on its walkway, or in an outer
/// gate's passage (within `IN_GATE` of its line; `inner`: the inner gates, indices into `Input::walls`, ways through). A capture point
/// there is the walls' (the user, 2026-12-07: "not counting walls").
pub fn on_fort_piece(input: &Input, p: P, inner: &[usize]) -> bool {
    let near_ring = |r: &Vec<P>| {
        r.len() >= 3 && (inside(p, r) || (0..r.len()).any(|i| crate::raster::seg_dist(p, r[i], r[(i + 1) % r.len()]) <= ON_FORT))
    };
    input.walls.iter().enumerate().any(|(i, w)| {
        w.footprint.iter().any(near_ring)
            || w.walkway.windows(2).any(|s| crate::raster::seg_dist(p, s[0], s[1]) <= 3.0)
            || (w.gate && !inner.contains(&i) && crate::raster::seg_dist(p, w.ends[0], w.ends[1]) <= IN_GATE)
    })
}

/// The way from a gate into the town: the unit normal to its line on the city side (from an inner gate, either). `None` when neither
/// side is inside.
fn city_side(g: &Grid, town: &Settlement, w: &crate::WallPiece) -> Option<P> {
    let mid = [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0];
    let (dx, dz) = (w.ends[1][0] - w.ends[0][0], w.ends[1][1] - w.ends[0][1]);
    let l = dx.hypot(dz).max(1e-6);
    let n = [-dz / l, dx / l];
    let inside_at = |s: f64, d: f64| g.at([mid[0] + s * n[0] * d, mid[1] + s * n[1] * d]).is_some_and(|k| town.interior[k]);
    let inward = |s: f64| (10..=40).step_by(5).any(|d| inside_at(s, f64::from(d)));
    let s = [1.0, -1.0].into_iter().find(|&s| inward(s) && !inward(-s)).or_else(|| [1.0, -1.0].into_iter().find(|&s| inward(s)))?;
    Some([n[0] * s, n[1] * s])
}

/// The streets leaving a junction at k that are real ones: past the junction's own open ground (its clearance) they go on for
/// `BRANCH_LONG` at least, `BRANCH_WIDE` wide or more; not a spur off a building's corner, nor a seed's spur.
fn real_branches(g: &Grid, skel: &Mask, spurs: &Mask, clearance: &[f64], k: usize) -> usize {
    let r = clearance[k] + 6.0;
    let far = r + BRANCH_LONG;
    // Along the skeleton from k, out to `far`.
    let mut d: HashMap<usize, f64> = HashMap::from([(k, 0.0)]);
    let mut q = VecDeque::from([k]);
    while let Some(c) = q.pop_front() {
        for (di, dj) in N8 {
            let Some(n) = g.step(c, (di, dj)) else { continue };
            if !skel[n] || spurs[n] {
                continue;
            }

            let nd = d[&c] + g.cell * if di != 0 && dj != 0 { std::f64::consts::SQRT_2 } else { 1.0 };
            if nd <= far && d.get(&n).is_none_or(|&o| nd < o) {
                d.insert(n, nd);
                q.push_back(n);
            }
        }
    }

    // The branches where they leave the junction's open ground: the cells at r, in groups; a real one goes on to `far` and is wide.
    let ring: Vec<usize> = d.iter().filter(|&(_, &x)| x >= r && x < r + 2.0 * g.cell).map(|(&c, _)| c).collect();
    let mut group: HashMap<usize, usize> = HashMap::new();
    let mut groups = 0;
    for &c in &ring {
        if group.contains_key(&c) {
            continue;
        }

        let mut stack = vec![c];
        group.insert(c, groups);
        while let Some(x) = stack.pop() {
            for dd in N8 {
                if let Some(n) = g.step(x, dd)
                    && ring.contains(&n)
                    && !group.contains_key(&n)
                {
                    group.insert(n, groups);
                    stack.push(n);
                }
            }
        }

        groups += 1;
    }

    (0..groups)
        .filter(|&id| {
            let cells: Vec<usize> = group.iter().filter(|&(_, &x)| x == id).map(|(&c, _)| c).collect();
            let wide = cells.iter().map(|&c| clearance[c]).fold(0.0, f64::max) * 2.0 >= BRANCH_WIDE;
            // It goes on: a cell further out reached through it (the walk from its cells outward).
            let mut seen: BTreeSet<usize> = cells.iter().copied().collect();
            let mut stack = cells.clone();
            let mut long = false;
            while let Some(x) = stack.pop() {
                if d[&x] >= far - 2.0 * g.cell {
                    long = true;
                    break;
                }

                for dd in N8 {
                    if let Some(n) = g.step(x, dd)
                        && d.get(&n).is_some_and(|&y| y > d[&x])
                        && seen.insert(n)
                    {
                        stack.push(n);
                    }
                }
            }

            wide && long
        })
        .count()
}

/// ---- 4. Regions: each free cell's owner (a seed, `usize::MAX` for none), the free ground split between the seeds, each within its
/// reach. The nodes' rectangles start in them; the streets are worked out again from the capped Boundaries (step 5). (No node is added
/// where a piece of street touches three: the user, 2026-12-08, it put a second node beside another on the same street; the piece
/// joins each node it touches to the nearest of the others.)
fn regions(g: &Grid, space: &Space, seeds: &[Seed]) -> Vec<usize> {
    let Space { free, clearance, .. } = space;
    let sources: Vec<(usize, f64)> = seeds.iter().map(|s| (s.cell, reach(s.kind, clearance[s.cell]))).collect();
    g.geodesic_split(free, &sources).0
}

/// ---- 5. Shapes (`out.nodes`) and the edges between them (`out.edges`): the streets of the pieces, area connections or streets
/// between touching regions, and streets joining the graph's parts through the gates.
fn shapes_and_streets(input: &Input, ground: &Ground, space: &Space, seeds: &[Seed], owner: &[usize], out: &mut Layout) {
    let g = &ground.g;
    let Space { free, skel, clearance, .. } = space;
    let mut cells_of: Vec<Vec<usize>> = vec![vec![]; seeds.len()];
    for (k, &o) in owner.iter().enumerate() {
        if o != usize::MAX {
            cells_of[o].push(k);
        }
    }

    let mut boxes: Vec<Rect> = seeds
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mine: Vec<P> = cells_of[i].iter().copied().filter(|&k| skel[k]).map(|k| g.centre(k)).collect();
            grow_rect(g, free, owner, clearance, i, s, &mine)
        })
        .collect();
    separate(&mut boxes);

    // The Boundaries: the free ground nearer to each node than to the others, well past the streets' mouths, its outline grown onto the
    // buildings' faces (not onto the no-go regions and the walls), capped where it runs into a street.
    let blocked: Mask = (0..g.len()).map(|k| ground.nogo[k] || ground.buildings[k] || ground.walls[k] || ground.sea[k]).collect();
    // An inner gate's opened passage is a wall's too for the Boundaries: they stop at it, a street runs through it.
    let mut passage = g.mask();
    for &w in &ground.inner {
        for &c in &ground.wall_cells[w] {
            passage[c] = !ground.walls[c];
        }
    }

    let keep_out: Mask = (0..g.len()).map(|k| ground.nogo[k] || ground.walls[k] || passage[k]).collect();
    let to_face = g.distance(&blocked);
    // Each as far as its first rectangle and `BOUNDARY_MARGIN` past it: in open ground (no faces to cap it at) a street between two
    // nodes stays a street.
    let sources: Vec<(usize, f64)> = seeds.iter().zip(&boxes).map(|(s, r)| (s.cell, r.hx.hypot(r.hz) + BOUNDARY_MARGIN)).collect();
    let (wide, _) = g.geodesic_split(free, &sources);
    let mut wide_of: Vec<Vec<usize>> = vec![vec![]; seeds.len()];
    for (k, &o) in wide.iter().enumerate() {
        if o != usize::MAX {
            wide_of[o].push(k);
        }
    }

    // Made in turn, each kept off what the ones before took (two grown onto a thin building from either side would overlap).
    // What the ones before took, and that with a cell round it (what a cut or a laid side may not cross: cells are coarse).
    let mut taken = g.mask();
    let mut taken_near = g.mask();
    let mut boundaries: Vec<Vec<P>> = vec![];
    let faces = faces_of(input);
    for i in 0..seeds.len() {
        // Its first rectangle's ground, but what an earlier Boundary took.
        let mine: Vec<usize> = g.polygon_cells(&boxes[i].corners()).into_iter().filter(|&k| !taken_near[k]).collect();
        let mut cells: Vec<usize> = wide_of[i].iter().copied().filter(|&k| !taken[k] && !passage[k]).collect();
        cells.extend(&mine);
        // Grown onto the faces, not onto the no-go regions, the walls and the other nodes' ground.
        let stop: Mask = (0..g.len()).map(|k| keep_out[k] || taken[k] || (wide[k] != i && wide[k] != usize::MAX)).collect();
        let outline = local_outline_opened(g, &cells, &mine, SLIVER, 3.0, Some(&stop));
        let near = |p: P| g.at(p).is_none_or(|k| to_face[k] <= FACE_TOUCH);
        let clear = |p: P| g.at(p).is_some_and(|k| !blocked[k] && !taken_near[k] && (wide[k] == i || wide[k] == usize::MAX));
        let free_of_others = |p: P| g.at(p).is_none_or(|k| !taken_near[k]);
        let b = follow_faces(
            &simplify_loop(&cap_at_mouths(&outline, &boxes[i].corners(), &near, &clear), 0.5),
            &faces,
            &free_of_others,
            boxes[i].c,
        );
        g.fill_polygon(&mut taken, &b);
        g.fill_polygon(&mut taken_near, &b);
        let mut ring = b.clone();
        ring.push(b[0]);
        for k in line_cells(g, &ring, CELL) {
            taken_near[k] = true;
        }

        boundaries.push(b);
    }

    // The rectangles as big as they get: each grown from its seed on the free ground inside its capped Boundary (the Boundaries do not
    // overlap, so neither do they), at the angle that gives the largest.
    let mut inside_of = vec![usize::MAX; g.len()];
    for (i, b) in boundaries.iter().enumerate() {
        for k in g.polygon_cells(b) {
            if inside_of[k] == usize::MAX {
                inside_of[k] = i;
            }
        }
    }

    for (i, r) in boxes.iter().enumerate() {
        for k in g.polygon_cells(&r.corners()) {
            inside_of[k] = i;
        }
    }

    for (i, s) in seeds.iter().enumerate() {
        let ok = |p: P| g.at(p).is_some_and(|k| inside_of[k] == i && !blocked[k]);
        if let Some(r) = largest_box(g.centre(s.cell), &s.anchors, boxes[i].u, &ok) {
            boxes[i] = r;
        }
    }

    for (i, s) in seeds.iter().enumerate() {
        let r = &boxes[i];
        out.nodes.push(Node { kind: s.kind, centre: r.c, bbox: r.corners(), boundary: boundaries[i].clone() });
    }

    // From here a node's ground is its capped Boundary's (with its rectangle): the streets are the skeleton outside every one, so a
    // street crosses no node but its two.
    let owner: Vec<usize> = (0..g.len()).map(|k| if free[k] { inside_of[k] } else { usize::MAX }).collect();
    let comps = street_pieces(g, skel, &owner);

    // Each piece joins the nodes it touches: two, the one to the other; more, each to the nearest of the others.
    let mut pairs: Vec<(usize, usize, usize)> = vec![];
    for (p, c) in comps.iter().enumerate() {
        for &a in &c.touches {
            let near =
                c.touches.iter().copied().filter(|&b| b != a).min_by(|&x, &y| {
                    dist(out.nodes[a].centre, out.nodes[x].centre).total_cmp(&dist(out.nodes[a].centre, out.nodes[y].centre))
                });
            if let Some(b) = near {
                pairs.push((p, a.min(b), a.max(b)));
            }
        }
    }

    let mut joined: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (p, a, b) in pairs {
        let c = &comps[p];
        if joined.contains(&(a, b)) {
            continue;
        }

        // Joined once there is an edge (else the touching regions or the parts' joining below try again).
        let set: BTreeSet<usize> = c.cells.iter().copied().collect();
        let ok = |k: usize| skel[k] && (set.contains(&k) || owner[k] == a || owner[k] == b);
        if let Some(e) = bfs_path(g, seeds[a].cell, ok, |k| k == seeds[b].cell).and_then(|path| street(g, &boxes, a, b, &path)) {
            joined.insert((a.min(b), a.max(b)));
            out.edges.push(e);
        }
    }

    // Touching regions (a shared border of 8 units at least) not joined by a street: an area connection when their rectangles are
    // close (CA's: ~20 units), else a street through the two regions.
    let mut touching: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for k in 0..g.len() {
        let a = owner[k];
        if a == usize::MAX {
            continue;
        }

        for d in [(1, 0), (0, 1)] {
            if let Some(n) = g.step(k, d) {
                let b = owner[n];
                if b != usize::MAX && b != a {
                    *touching.entry((a.min(b), a.max(b))).or_default() += 1;
                }
            }
        }
    }

    for (&(a, b), &n) in &touching {
        if (n as f64) * CELL < 8.0 || joined.contains(&(a, b)) {
            continue;
        }

        let (ra, rb) = (&boxes[a], &boxes[b]);
        let (qa, qb) = facing(ra, rb);
        if dist(qa, qb) <= MAX_CONNECTION && only_through(g, &owner, &[qa, qb], a, b) {
            joined.insert((a, b));
            out.edges.push(Edge { kind: EdgeKind::AreaConnection, line: vec![qa, qb], sides: vec![], nodes: Some((a, b)) });
            continue;
        }

        let ok = |k: usize| free[k] && (owner[k] == a || owner[k] == b);
        if let Some(e) = bfs_path(g, seeds[a].cell, ok, |k| k == seeds[b].cell).and_then(|path| street(g, &boxes, a, b, &path)) {
            joined.insert((a, b));
            out.edges.push(e);
        }
    }

    // Parts of the graph joined: the nearest two nodes of two parts by a street through the free space and the gates (inner walls split
    // a town into parts joined by their gates), while that helps.
    let mut gate_cells = g.mask();
    for (w, cells) in input.walls.iter().zip(&ground.wall_cells) {
        if w.gate {
            for &c in cells {
                gate_cells[c] = true;
            }
        }
    }

    let passable: Mask = (0..g.len()).map(|k| free[k] || gate_cells[k]).collect();

    for _ in 0..out.nodes.len() {
        let part = graph_labels(out.nodes.len(), &joined);
        let mut best: Option<(f64, usize, usize)> = None;
        for a in 0..out.nodes.len() {
            for b in a + 1..out.nodes.len() {
                let d = dist(out.nodes[a].centre, out.nodes[b].centre);
                if part[a] != part[b] && best.is_none_or(|x| d < x.0) {
                    best = Some((d, a, b));
                }
            }
        }

        let Some((_, a, b)) = best else { break };
        let path = bfs_path(g, seeds[a].cell, |k| passable[k], |k| k == seeds[b].cell);
        match path.and_then(|path| street(g, &boxes, a, b, &path)) {
            Some(e) => {
                joined.insert((a.min(b), a.max(b)));
                out.edges.push(e);
            }
            None => break,
        }
    }

    // The streets' sides as *Fit the street boundaries* makes them: the outline of the walkable ground between the two nodes'
    // Boundaries, stopping at every other node's. Where their Boundaries meet (no ground left between them), an area connection.
    let nodes = out.nodes.clone();
    for e in out.edges.iter_mut().filter(|e| e.kind == EdgeKind::Street) {
        let Some((a, b)) = e.nodes else { continue };
        let others: Vec<Node> = nodes.iter().enumerate().filter(|&(k, _)| k != a && k != b).map(|(_, n)| n.clone()).collect();
        match street_sides(input, &e.line, &nodes[a], &nodes[b], &others) {
            Some(sides) => e.sides = sides.to_vec(),
            None => {
                // Its line across: the rectangles' facing points, else the street's ends, else the points of each nearest to where
                // the street goes from one Boundary into the other; one that crosses no other node's ground (else the street's line).
                let (ra, rb) = (&boxes[a], &boxes[b]);
                let at = e.line.iter().copied().find(|&p| inside(p, &nodes[b].boundary)).unwrap_or(e.line[e.line.len() - 1]);
                let (fa, fb) = facing(ra, rb);
                let candidates = [vec![fa, fb], vec![e.line[0], e.line[e.line.len() - 1]], vec![ra.clamp(at, 2.0), rb.clamp(at, 2.0)]];
                if let Some(l) = candidates.into_iter().find(|l| only_through(g, &owner, l, a, b)) {
                    e.line = l;
                }

                e.kind = EdgeKind::AreaConnection;
                e.sides.clear();
            }
        }
    }

    let parts = graph_parts(out.nodes.len(), &joined);
    if parts > 1 {
        out.warnings
            .push(format!("the street graph is in {parts} parts: some nodes cannot be reached from the others along the free ground"));
    }
}

/// ---- 6. Wall edges, the separators that close the ring where the walls don't (a warning where it stays open), the walls' zones and
/// the palisade's edges.
fn wall_edges(input: &Input, ground: &Ground, town: &Settlement, out: &mut Layout) {
    let g = &ground.g;
    for run in wall_runs(input, g, &ground.nogo, &town.region) {
        out.edges.push(Edge { kind: EdgeKind::Wall, line: run, sides: vec![], nodes: None });
    }

    out.separators =
        separators(&out.perimeter, &out.edges.iter().filter(|e| e.kind == EdgeKind::Wall).map(|e| e.line.clone()).collect::<Vec<_>>());
    let runs: Vec<(Vec<P>, Vec<P>)> = out
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Wall)
        .flat_map(|e| zone_runs(&e.line, 250.0, 60.0))
        .filter_map(|l| strip(&l, WALL_ZONE_HALF, 10.0).map(|z| (l, z)))
        .collect();
    let (zones, dropped) = disjoint_zones(runs);
    out.wall_zones = zones;
    if dropped > 0 {
        out.warnings.push(format!("{dropped} wall zone(s) left out: they could not be kept apart from the next ones"));
    }

    // The ring closed: walls, separators and no-go regions keep the outside from the town (as in CA's tiles but one).
    let wall_lines: Vec<&Vec<P>> = out.edges.iter().filter(|e| e.kind == EdgeKind::Wall).map(|e| &e.line).collect();
    if !out.separators.is_empty() {
        let mut ring = ground.nogo.clone();
        for l in wall_lines.into_iter().chain(&out.separators) {
            for c in line_cells(g, l, 2.0) {
                ring[c] = true;
            }
        }

        let pass: Mask = ring.iter().map(|&r| !r).collect();
        let reached = g.flood(&pass, (0..g.len()).filter(|&k| g.on_border(k)));
        if reached[town.seed] {
            // Where: the stretches of the perimeter the outside comes through.
            let mut lp = out.perimeter.clone();
            lp.push(lp[0]);
            let mut at: Vec<P> = vec![];
            for p in resample(&lp, 5.0) {
                if g.at(p).is_some_and(|k| reached[k]) && at.iter().all(|&q| dist(p, q) > 60.0) {
                    at.push(p);
                }
            }

            let list = at.iter().take(4).map(|p| format!("({:.0}, {:.0})", p[0], p[1])).collect::<Vec<_>>().join(", ");
            out.warnings
                .push(format!("the walls, separators and no-go regions leave the ring around the town open (the perimeter near {list})"));
        }
    }

    for r in ground.runs.iter().filter(|r| r.pieces.len() >= 2) {
        out.edges.push(Edge { kind: EdgeKind::Palisade, line: simplify(&r.line(), 0.5), sides: vec![], nodes: None });
    }

    if input.walls.iter().any(|w| !w.platforms.is_empty()) && !out.edges.iter().any(|e| e.kind == EdgeKind::Wall) {
        out.warnings.push("the settlement has fort pieces but none with a walkway along the perimeter: no wall edges".to_owned());
    }
}

/// The AI separators that close the ring where the walls don't (CA's: walls, separators and no-go regions close it in 47 of 48 walled
/// tiles): each stretch of the perimeter further than `SEPARATOR_WALL` from every wall edge, from the wall line at one end to the wall
/// line at the other. None without walls, or when the walls run along the whole perimeter.
fn separators(perimeter: &[P], walls: &[Vec<P>]) -> Vec<Vec<P>> {
    if walls.is_empty() || perimeter.len() < 3 {
        return vec![];
    }

    let mut ring = perimeter.to_vec();
    ring.push(perimeter[0]);
    let mut samples = resample(&ring, 5.0);
    samples.pop();
    // By a wall: near a wall line, beside it (not off a run's end: the ring goes on past the end, a separator closes it).
    let beside_wall = |p: P| {
        let mut best = (f64::MAX, false);
        for w in walls {
            let last = w.len() - 1;
            for (i, s) in w.windows(2).enumerate() {
                let (a, b) = (s[0], s[1]);
                let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                let l2 = dx * dx + dz * dz;
                let t = if l2 > 0.0 { ((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2 } else { 0.0 };
                let off_end = (i == 0 && t < 0.0) || (i + 1 == last && t > 1.0);
                let d = crate::raster::seg_dist(p, a, b);
                if d < best.0 {
                    best = (d, off_end);
                }
            }
        }

        best.0 <= SEPARATOR_WALL && !best.1
    };
    let mut near: Vec<bool> = samples.iter().map(|&p| beside_wall(p)).collect();
    let n = samples.len();
    // Short stretches away from the walls are the walls' own bends (closed by them); then short wall bits between separators go.
    flip_short(&mut near, false, 6);
    flip_short(&mut near, true, 4);
    // A town whose walls are not its outline (a minor town's citadel) has none, as CA's.
    if (near.iter().filter(|&&x| x).count() as f64) < SEPARATOR_MIN_WALLED * n as f64 {
        return vec![];
    }

    let Some(start) = near.iter().position(|&n| n) else { return vec![] };

    // The nearest point on the wall lines.
    let onto_wall = |p: P| {
        let mut best = (f64::MAX, p);
        for s in walls.iter().flat_map(|w| w.windows(2)) {
            let (a, b) = (s[0], s[1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let l2 = dx * dx + dz * dz;
            let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let q = [a[0] + t * dx, a[1] + t * dz];
            if dist(p, q) < best.0 {
                best = (dist(p, q), q);
            }
        }

        best.1
    };

    let mut out = vec![];
    let mut i = 0;
    while i < n {
        let k = (start + i) % n;
        if near[k] {
            i += 1;
            continue;
        }

        // A stretch away from the walls: from the last sample by a wall to the next one.
        let mut line = vec![onto_wall(samples[(k + n - 1) % n])];
        while i < n && !near[(start + i) % n] {
            line.push(samples[(start + i) % n]);
            i += 1;
        }

        line.push(onto_wall(samples[(start + i) % n]));
        if line.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>() >= 10.0 {
            out.push(simplify(&line, 3.0));
        }
    }

    out
}

/// Runs of `value` shorter than `max` in a ring of flags flipped.
fn flip_short(flags: &mut [bool], value: bool, max: usize) {
    let n = flags.len();
    let Some(start) = flags.iter().position(|&f| f != value) else { return };
    let mut i = 0;
    while i < n {
        let k = (start + i) % n;
        if flags[k] != value {
            i += 1;
            continue;
        }

        let run: Vec<usize> = (i..n).map(|j| (start + j) % n).take_while(|&j| flags[j] == value).collect();
        i += run.len();
        if run.len() < max {
            for j in run {
                flags[j] = !value;
            }
        }
    }
}

/// Points along the line at most `step` apart (its own points kept).
/// [`resample`] for the checks.
pub fn resample_line(line: &[P], step: f64) -> Vec<P> {
    resample(line, step)
}

fn resample(line: &[P], step: f64) -> Vec<P> {
    // A step of 0 (or not a number) would ask for usize::MAX points a segment: the line's own points then.
    if !(step > 0.0) {
        return line.to_vec();
    }

    let mut out = vec![];
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = (dist(a, b) / step).ceil().max(1.0) as usize;
        for i in 0..n {
            let t = i as f64 / n as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }

    if let Some(&l) = line.last() {
        out.push(l);
    }

    out
}

/// The cells within `r` of a polyline.
fn line_cells(g: &Grid, line: &[P], r: f64) -> Vec<usize> {
    let mut out = vec![];
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (k0, k1) = (g.clamp([a[0].min(b[0]) - r, a[1].min(b[1]) - r]), g.clamp([a[0].max(b[0]) + r, a[1].max(b[1]) + r]));
        for j in k0 / g.w..=k1 / g.w {
            for i in k0 % g.w..=k1 % g.w {
                let k = j * g.w + i;
                if crate::raster::seg_dist(g.centre(k), a, b) <= r {
                    out.push(k);
                }
            }
        }
    }

    out
}

/// The settlement's free inside: the open pocket around the seed, and the pockets inner walls split from it: those holding one of
/// `with` (capture points), and those across a wall or a rock (`POCKET_GAP`) from what is in, while there are more.
fn pockets(g: &Grid, raw: &Mask, outside: &Mask, seed: usize, with: &[usize]) -> Mask {
    let not_out: Mask = (0..g.len()).map(|k| !outside[k] && !raw[k]).collect();
    let (pocket, sizes) = g.components(&not_out);
    let mut taken = vec![false; sizes.len()];
    if pocket[seed] == usize::MAX {
        return g.mask();
    }

    taken[pocket[seed]] = true;
    for &k in with {
        if pocket[k] != usize::MAX {
            taken[pocket[k]] = true;
        }
    }

    loop {
        let now: Mask = pocket.iter().map(|&p| p != usize::MAX && taken[p]).collect();
        let near = g.dilate(&now, POCKET_GAP);
        let mut more = false;
        for k in 0..g.len() {
            let p = pocket[k];
            if p != usize::MAX && !taken[p] && near[k] && (sizes[p] as f64) * g.cell * g.cell >= 2000.0 {
                taken[p] = true;
                more = true;
            }
        }

        if !more {
            return pocket.iter().map(|&p| p != usize::MAX && taken[p]).collect();
        }
    }
}

/// What tells where a settlement without capture points is (a decompiled tile has none): its gates, and the blocks of its densest
/// quarter (no-go regions, where the houses stand in CA's towns; houses; fort pieces: a town without gates may have a walled court).
struct TownMarks {
    gates: Vec<P>,

    /// Each block's outline (points along it) and its weight, its area; not what is larger than `MAX_BLOCK_AREA`, a hillside.
    blocks: Vec<(Vec<P>, f64)>,
}

/// How much of the marks a ground reaches: the share of the gates and of the blocks' outlines by their weight (1 where there are none).
#[derive(Clone, Copy)]
struct Reached {
    gates: f64,
    blocks: f64,
}

impl Reached {
    fn score(self) -> f64 {
        self.gates + self.blocks
    }

    /// The settlement's: every gate opens on it, and most of the quarter's blocks stand along it (some stand apart).
    fn enough(self) -> bool {
        self.gates >= 1.0 && self.blocks >= ENOUGH_BLOCKS
    }
}

impl TownMarks {
    fn new(input: &Input) -> Self {
        let gates = input.walls.iter().filter(|w| w.gate).map(gate_middle).collect();
        let blocks: Vec<(&Vec<P>, P, f64)> = input
            .nogo
            .iter()
            .chain(&input.obstacles)
            .chain(input.walls.iter().flat_map(|w| &w.footprint))
            .filter(|r| r.len() >= 3)
            .map(|r| (r, mean(r), area2(r).abs() / 2.0))
            .filter(|b| (MIN_HOUSE_AREA..=MAX_BLOCK_AREA).contains(&b.2))
            .collect();
        let around = |c: P| blocks.iter().filter(move |b| dist(b.1, c) <= QUARTER);
        let weight = |c: P| around(c).map(|b| b.2).sum::<f64>();
        let densest = blocks.iter().map(|b| (b.1, weight(b.1))).max_by(|a, b| a.1.total_cmp(&b.1));
        let blocks = densest.map(|(c, _)| around(c).map(|b| (resample(b.0, MARK_REACH / 2.0), b.2)).collect()).unwrap_or_default();
        Self { gates, blocks }
    }

    fn is_empty(&self) -> bool {
        self.gates.is_empty() && self.blocks.is_empty()
    }

    /// The middle of them all.
    fn middle(&self) -> P {
        let all: Vec<P> = self.gates.iter().copied().chain(self.blocks.iter().map(|b| mean(&b.0))).collect();
        mean(&all)
    }

    fn reached(&self, near: &Mask, g: &Grid) -> Reached {
        let at = |p: P| g.at(p).is_some_and(|k| near[k]);
        let share = |n: f64, of: f64| if of > 0.0 { n / of } else { 1.0 };
        Reached {
            gates: share(self.gates.iter().filter(|&&p| at(p)).count() as f64, self.gates.len() as f64),
            blocks: share(
                self.blocks.iter().map(|b| b.1 * b.0.iter().filter(|&&p| at(p)).count() as f64 / b.0.len() as f64).sum(),
                self.blocks.iter().map(|b| b.1).sum(),
            ),
        }
    }
}

/// The middle of some points.
fn mean(pts: &[P]) -> P {
    let n = pts.len().max(1) as f64;
    [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n]
}

/// The middle of a gate's line.
fn gate_middle(w: &WallPiece) -> P {
    [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0]
}

/// The enclosed ground (`pockets`) that reaches the most of the marks: its cell nearest their middle, and how much. `None` when none
/// reaches any.
fn marked_ground(g: &Grid, raw: &Mask, outside: &Mask, marks: &TownMarks) -> Option<(usize, Reached)> {
    let open: Mask = (0..g.len()).map(|k| !raw[k] && !outside[k]).collect();
    let (label, sizes) = g.components(&open);
    let mut best: Option<(usize, Reached)> = None;
    let mut seen = g.mask();
    // The larger pockets first: those next to one are its ground too, and not tried again.
    let mut first: Vec<Option<usize>> = vec![None; sizes.len()];
    for k in (0..g.len()).filter(|&k| open[k]) {
        first[label[k]].get_or_insert(k);
    }

    let mut order: Vec<usize> = (0..sizes.len()).filter(|&i| sizes[i] as f64 * g.cell * g.cell >= MIN_TOWN_POCKET).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i]));
    for start in order.into_iter().filter_map(|i| first[i]) {
        if seen[start] {
            continue;
        }

        let ground = pockets(g, raw, outside, start, &[]);
        for (s, &c) in seen.iter_mut().zip(&ground) {
            *s |= c;
        }

        let reached = marks.reached(&g.dilate(&ground, MARK_REACH), g);
        if reached.score() > best.map_or(0.0, |(_, b)| b.score())
            && let Some(seed) = nearest(g, marks.middle(), |k| ground[k], MAX_CAPTURE_REACH)
        {
            best = Some((seed, reached));
        }
    }

    best
}

/// Where the settlement is: the main capture point, else any, else the middle of the walls, else the map's.
fn settlement_seed(input: &Input) -> P {
    if let Some(c) = input.captures.iter().find(|c| c.major).or(input.captures.first()) {
        return c.at;
    }

    let pts: Vec<P> = input.walls.iter().flat_map(|w| w.ends).collect();
    if !pts.is_empty() {
        let n = pts.len() as f64;
        return [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
    }

    let (lo, hi) = input.bounds;
    [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
}

/// The cell nearest `p` (within `within`) for which `ok` holds.
fn nearest(g: &Grid, p: P, ok: impl Fn(usize) -> bool, within: f64) -> Option<usize> {
    let c = g.clamp(p);
    let r = (within / g.cell).ceil() as isize;
    let mut best: Option<(f64, usize)> = None;
    for dj in -r..=r {
        for di in -r..=r {
            let Some(k) = g.step(c, (di, dj)) else { continue };
            if !ok(k) {
                continue;
            }

            let d = dist(g.centre(k), p);
            if d <= within && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, k));
            }
        }
    }

    best.map(|(_, k)| k)
}

/// The largest outer outline of the mask, simplified.
fn outer_loop(g: &Grid, m: &Mask, tol: f64) -> Vec<P> {
    let filled = g.fill_holes(m);
    g.contours(&filled)
        .into_iter()
        .max_by(|a, b| area2(a).abs().total_cmp(&area2(b).abs()))
        .map(|l| simplify_loop(&l, tol))
        .unwrap_or_default()
}

/// Unset parts enclosed by set cells and smaller than `max_area` are set.
fn fill_small_holes(g: &Grid, m: &mut Mask, max_area: f64) {
    let filled = g.fill_holes(m);
    let holes: Mask = (0..g.len()).map(|k| filled[k] && !m[k]).collect();
    let (label, sizes) = g.components(&holes);
    for k in 0..g.len() {
        if label[k] != usize::MAX && sizes[label[k]] as f64 * g.cell * g.cell < max_area {
            m[k] = true;
        }
    }
}

/// Set parts smaller than `min_area` are unset, but for the one holding `keep`.
/// The gates with the map's edge reachable from neither side (the walls, no-go and sea as the barrier): their sides are both the
/// settlement's.
fn inner_gates(input: &Input, g: &Grid, walls: &Mask, others: &Mask) -> Vec<usize> {
    let barrier: Mask = (0..g.len()).map(|k| walls[k] || others[k]).collect();
    let pass: Mask = barrier.iter().map(|&b| !b).collect();
    let outside = g.flood(&pass, (0..g.len()).filter(|&k| g.on_border(k)));
    input
        .walls
        .iter()
        .enumerate()
        .filter(|(_, w)| w.gate)
        .filter_map(|(i, w)| {
            let mid = [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0];
            let (dx, dz) = (w.ends[1][0] - w.ends[0][0], w.ends[1][1] - w.ends[0][1]);
            let l = dx.hypot(dz).max(1e-6);
            let n = [-dz / l, dx / l];
            // A side: its ground just past the gate's footprint (open ground, not the barrier).
            let side = |s: f64| {
                (10..=40)
                    .step_by(5)
                    .filter_map(|d| g.at([mid[0] + s * n[0] * f64::from(d), mid[1] + s * n[1] * f64::from(d)]))
                    .find(|&k| !barrier[k])
            };
            let (a, b) = (side(1.0)?, side(-1.0)?);
            (!outside[a] && !outside[b]).then_some(i)
        })
        .collect()
}

/// A gate's passage: its cells within a third of its length of the line across its middle.
fn gate_passage(g: &Grid, w: &WallPiece, cells: &[usize]) -> Vec<usize> {
    let mid = [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0];
    let (dx, dz) = (w.ends[1][0] - w.ends[0][0], w.ends[1][1] - w.ends[0][1]);
    let l = dx.hypot(dz).max(1e-6);
    let along = [dx / l, dz / l];
    cells
        .iter()
        .copied()
        .filter(|&k| {
            let p = g.centre(k);
            ((p[0] - mid[0]) * along[0] + (p[1] - mid[1]) * along[1]).abs() <= l / 3.0
        })
        .collect()
}

/// A line cut where it turns by more than `corner` degrees and into pieces of at most `max_len` (a closed ring into several), so each
/// piece's strip is a simple polygon.
fn zone_runs(line: &[P], max_len: f64, corner: f64) -> Vec<Vec<P>> {
    let mut out = vec![];
    let mut cur: Vec<P> = vec![];
    let mut len = 0.0;
    for (i, &p) in line.iter().enumerate() {
        if let Some(&q) = cur.last() {
            len += dist(q, p);
        }

        cur.push(p);
        let turn = (i > 0 && i + 1 < line.len()).then(|| {
            let (a, b) = ([p[0] - line[i - 1][0], p[1] - line[i - 1][1]], [line[i + 1][0] - p[0], line[i + 1][1] - p[1]]);
            (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]).abs().to_degrees()
        });
        if i + 1 < line.len() && (len >= max_len || turn.is_some_and(|t| t > corner)) {
            out.push(std::mem::take(&mut cur));
            cur.push(p);
            len = 0.0;
        }
    }

    if cur.len() >= 2 {
        out.push(cur);
    }

    out
}

/// A closed strip `half` either side of a line (its points about `step` apart): the left side along it, the right side back; none for a
/// line shorter than a step.
fn strip(line: &[P], half: f64, step: f64) -> Option<Vec<P>> {
    let total = line.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
    if line.len() < 2 || total < step {
        return None;
    }

    // Even points along it, each with the direction there.
    let n = (total / step).ceil() as usize;
    let mut pts = vec![];
    let (mut seg, mut acc) = (0, 0.0);
    for k in 0..=n {
        let at = total * k as f64 / n as f64;
        while seg + 2 < line.len() && acc + dist(line[seg], line[seg + 1]) < at {
            acc += dist(line[seg], line[seg + 1]);
            seg += 1;
        }

        let (a, b) = (line[seg], line[seg + 1]);
        let l = dist(a, b).max(1e-9);
        let t = ((at - acc) / l).clamp(0.0, 1.0);
        pts.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], [(b[0] - a[0]) / l, (b[1] - a[1]) / l]));
    }

    let side = |s: f64| pts.iter().map(move |&(p, d)| [p[0] - d[1] * half * s, p[1] + d[0] * half * s]);
    let mut out = side(1.0).collect::<Vec<_>>();
    out.extend(side(-1.0).collect::<Vec<_>>().into_iter().rev());
    Some(out)
}

/// Wall run ends closer than this (units) are one joint: the zones on either side are split at the bisector there.
const ZONE_JOINT: f64 = 5.0;

/// How far each zone keeps back from the line two zones are split at (units), so they do not even touch.
const ZONE_GAP: f64 = 0.5;

/// The smallest wall zone kept after the split (square units).
const MIN_ZONE_AREA: f64 = 100.0;

/// The wall runs' zones (each run's line and its strip) made disjoint: no two may share ground, the game keeps a building in one zone
/// only (the last made) and a gate opening or closing leaves the others' positions freed, which crashes the battle (docs/re/siege_ai.md).
/// Two overlapping strips are cut apart: at a joint (their runs' ends within `ZONE_JOINT`) along the bisector of the runs' directions,
/// else along the perpendicular bisector of the runs' closest points; a zone too small after the cut, or still overlapping, goes (the
/// smaller of the two). Returns the zones and how many went.
fn disjoint_zones(runs: Vec<(Vec<P>, Vec<P>)>) -> (Vec<Vec<P>>, usize) {
    use crate::raster::{clean, clip_half_plane, polygons_overlap};
    let mut zones: Vec<Option<(Vec<P>, Vec<P>)>> = runs.into_iter().map(|(l, z)| Some((l, clean(&z, true)))).collect();
    let mut dropped = 0;
    let size = |z: &[P]| area2(z).abs() / 2.0;
    for i in 0..zones.len() {
        for j in i + 1..zones.len() {
            let (Some((la, za)), Some((lb, zb))) = (&zones[i], &zones[j]) else { continue };
            if !polygons_overlap(za, zb) {
                continue;
            }

            let cut = split_line(la, lb).map(|(at, n)| {
                let a = clean(&clip_half_plane(za, at, n, ZONE_GAP), true);
                let b = clean(&clip_half_plane(zb, at, [-n[0], -n[1]], ZONE_GAP), true);
                (a, b)
            });
            match cut {
                Some((a, b)) if size(&a) >= MIN_ZONE_AREA && size(&b) >= MIN_ZONE_AREA && !polygons_overlap(&a, &b) => {
                    zones[i].as_mut().expect("zone i").1 = a;
                    zones[j].as_mut().expect("zone j").1 = b;
                }
                _ => {
                    let smaller = if size(za) < size(zb) { i } else { j };
                    zones[smaller] = None;
                    dropped += 1;
                }
            }
        }
    }

    (zones.into_iter().flatten().map(|(_, z)| z).collect(), dropped)
}

/// The line two wall runs' zones are split at: a point on it and its normal towards `a`'s side. None where the runs cross or run
/// along each other.
fn split_line(a: &[P], b: &[P]) -> Option<(P, P)> {
    let unit = |v: P| {
        let l = v[0].hypot(v[1]);
        (l > 1e-9).then(|| [v[0] / l, v[1] / l])
    };

    // A joint: the run's end and the direction from it into the run.
    let ends = |l: &[P]| {
        let n = l.len();
        [(l[0], [l[1][0] - l[0][0], l[1][1] - l[0][1]]), (l[n - 1], [l[n - 2][0] - l[n - 1][0], l[n - 2][1] - l[n - 1][1]])]
    };
    let joint = ends(a)
        .into_iter()
        .flat_map(|ea| ends(b).into_iter().map(move |eb| (ea, eb)))
        .filter(|(ea, eb)| dist(ea.0, eb.0) <= ZONE_JOINT)
        .min_by(|x, y| dist(x.0.0, x.1.0).total_cmp(&dist(y.0.0, y.1.0)));
    if let Some(((pa, da), (pb, db))) = joint {
        let (da, db) = (unit(da)?, unit(db)?);
        let at = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        return Some((at, unit([da[0] - db[0], da[1] - db[1]])?));
    }

    // Apart: the perpendicular bisector of the closest points.
    let (pa, pb) = a
        .windows(2)
        .flat_map(|s| b.windows(2).map(move |t| closest_points(s[0], s[1], t[0], t[1])))
        .min_by(|x, y| dist(x.0, x.1).total_cmp(&dist(y.0, y.1)))?;
    let n = unit([pa[0] - pb[0], pa[1] - pb[1]])?;
    Some(([(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0], n))
}

/// The closest points of segments `p`-`q` and `r`-`s` (the same point twice where they cross).
fn closest_points(p: P, q: P, r: P, s: P) -> (P, P) {
    let cross = |o: P, a: P, b: P| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let (d1, d2, d3, d4) = (cross(r, s, p), cross(r, s, q), cross(p, q, r), cross(p, q, s));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        let t = d1 / (d1 - d2);
        let x = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
        return (x, x);
    }

    let foot = |x: P, a: P, b: P| {
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dz * dz;
        let t = if l2 > 0.0 { (((x[0] - a[0]) * dx + (x[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
        [a[0] + dx * t, a[1] + dz * t]
    };
    [(p, foot(p, r, s)), (q, foot(q, r, s)), (foot(r, p, q), r), (foot(s, p, q), s)]
        .into_iter()
        .min_by(|x, y| dist(x.0, x.1).total_cmp(&dist(y.0, y.1)))
        .expect("four candidates")
}

/// The cells inside an odd number of the outlines: outlines holding others as holes.
fn even_odd(g: &Grid, outlines: &[Vec<P>]) -> Mask {
    let mut m = g.mask();
    for p in outlines {
        for k in g.polygon_cells(p) {
            m[k] = !m[k];
        }
    }

    m
}

fn keep_large_parts(g: &Grid, m: &mut Mask, min_area: f64, keep: usize) {
    let (label, sizes) = g.components(m);
    for k in 0..g.len() {
        if label[k] != usize::MAX && label[k] != label[keep] && (sizes[label[k]] as f64) * g.cell * g.cell < min_area {
            m[k] = false;
        }
    }
}

fn neighbours(g: &Grid, m: &Mask, k: usize) -> usize {
    N8.iter().filter(|&&d| g.step(k, d).is_some_and(|n| m[n])).count()
}

/// The number of separate runs of set cells around k: 1 at an end, 2 along a line, 3 or more at a junction.
fn crossings(g: &Grid, m: &Mask, k: usize) -> usize {
    let s: Vec<bool> = N8.iter().map(|&d| g.step(k, d).is_some_and(|n| m[n])).collect();
    let runs = (0..8).filter(|&i| !s[i] && s[(i + 1) % 8]).count();
    if runs == 0 && s.iter().any(|&x| x) { 1 } else { runs }
}

/// Short branches removed: an end not near an exit is taken off, `rounds` times, then lines left without a junction and shorter than
/// 20 units go.
fn prune(g: &Grid, skel: &mut Mask, keep: &Mask, rounds: usize) {
    for _ in 0..rounds {
        let ends: Vec<usize> = (0..g.len()).filter(|&k| skel[k] && !keep[k] && neighbours(g, skel, k) <= 1).collect();
        if ends.is_empty() {
            break;
        }

        for k in ends {
            skel[k] = false;
        }
    }

    let (label, sizes) = g.components(skel);
    for k in 0..g.len() {
        if label[k] != usize::MAX && (sizes[label[k]] as f64) * g.cell < 20.0 {
            skel[k] = false;
        }
    }
}

/// From an end, `n` cells back along the line.
fn walk_back(g: &Grid, skel: &Mask, mut k: usize, n: usize) -> usize {
    let mut prev = usize::MAX;
    for _ in 0..n {
        let next = N8.iter().filter_map(|&d| g.step(k, d)).find(|&c| skel[c] && c != prev);
        let Some(c) = next else { break };
        if crossings(g, skel, c) >= 3 {
            break;
        }

        prev = k;
        k = c;
    }

    k
}

#[derive(Clone, Debug)]
struct Seed {
    cell: usize,
    kind: NodeKind,

    /// The capture points its rectangle must hold.
    anchors: Vec<P>,

    /// Kept whatever its size: behind a gate, at the foot of a way up; and which, and whether it was moved for room once.
    keep: bool,
    gate: bool,
    moved: bool,
}

/// A node at cell k unless one is within `apart` (0: always). Returns whether it was added.
fn push_seed(seeds: &mut Vec<Seed>, g: &Grid, k: usize, kind: NodeKind, apart: f64) -> bool {
    let p = g.centre(k);
    if seeds.iter().any(|s| s.cell == k || (apart > 0.0 && dist(g.centre(s.cell), p) < apart)) {
        return false;
    }

    seeds.push(Seed { cell: k, kind, anchors: vec![], keep: false, gate: false, moved: false });
    true
}

/// How far along the ground a node's region reaches.
fn reach(kind: NodeKind, clearance: f64) -> f64 {
    match kind {
        NodeKind::Area => (clearance * 1.3 + 20.0).clamp(30.0, 60.0),
        NodeKind::Intersection => (clearance + 10.0).clamp(18.0, 32.0),
        NodeKind::Entry => 24.0,
    }
}

/// A piece of the skeleton outside every region: its cells and the nodes whose regions it touches.
struct Piece {
    cells: Vec<usize>,
    touches: Vec<usize>,
}

fn street_pieces(g: &Grid, skel: &Mask, owner: &[usize]) -> Vec<Piece> {
    let open: Mask = (0..g.len()).map(|k| skel[k] && owner[k] == usize::MAX).collect();
    let (label, sizes) = g.components(&open);
    let mut pieces: Vec<Piece> = sizes.iter().map(|_| Piece { cells: vec![], touches: vec![] }).collect();
    for (k, &l) in label.iter().enumerate() {
        if l == usize::MAX {
            continue;
        }

        pieces[l].cells.push(k);
        for &d in &N8 {
            if let Some(n) = g.step(k, d)
                && skel[n]
                && owner[n] != usize::MAX
                && !pieces[l].touches.contains(&owner[n])
            {
                pieces[l].touches.push(owner[n]);
            }
        }
    }

    // Two nodes whose regions meet on the skeleton touch through a piece of no cells.
    pieces.retain(|p| !p.touches.is_empty());
    pieces
}

/// The shortest 8-connected path from `start` to a cell where `goal` holds, through cells where `ok` holds.
fn bfs_path(g: &Grid, start: usize, ok: impl Fn(usize) -> bool, goal: impl Fn(usize) -> bool) -> Option<Vec<usize>> {
    let mut prev = HashMap::from([(start, usize::MAX)]);
    let mut q = VecDeque::from([start]);
    while let Some(k) = q.pop_front() {
        if goal(k) {
            let mut path = vec![k];
            let mut c = k;
            while prev[&c] != usize::MAX {
                c = prev[&c];
                path.push(c);
            }

            path.reverse();
            return Some(path);
        }

        // 4-neighbours first: straighter paths.
        for &d in N4.iter().chain(N8.iter().filter(|d| d.0 != 0 && d.1 != 0)) {
            if let Some(n) = g.step(k, d)
                && ok(n)
                && !prev.contains_key(&n)
            {
                prev.insert(n, k);
                q.push_back(n);
            }
        }
    }

    None
}

/// An oriented rectangle: centre, unit axis, half extents along the axis and across.
#[derive(Clone, Copy, Debug)]
struct Rect {
    c: P,
    u: P,
    hx: f64,
    hz: f64,
}

impl Rect {
    fn v(&self) -> P {
        [-self.u[1], self.u[0]]
    }

    fn point(&self, a: f64, b: f64) -> P {
        let v = self.v();
        [self.c[0] + self.u[0] * a + v[0] * b, self.c[1] + self.u[1] * a + v[1] * b]
    }

    /// Side 0 (+u), 1 (-u), 2 (+v), 3 (-v) moved out by `d`, the opposite side staying.
    fn pushed(&self, side: usize, d: f64) -> Rect {
        let (u, v) = (self.u, self.v());
        let (dir, along_u) = match side {
            0 => (u, true),
            1 => ([-u[0], -u[1]], true),
            2 => (v, false),
            _ => ([-v[0], -v[1]], false),
        };
        let c = [self.c[0] + dir[0] * d / 2.0, self.c[1] + dir[1] * d / 2.0];
        if along_u { Rect { c, hx: self.hx + d / 2.0, ..*self } } else { Rect { c, hz: self.hz + d / 2.0, ..*self } }
    }

    /// A side's edge (its two corners).
    fn edge(&self, side: usize) -> (P, P) {
        match side {
            0 => (self.point(self.hx, -self.hz), self.point(self.hx, self.hz)),
            1 => (self.point(-self.hx, -self.hz), self.point(-self.hx, self.hz)),
            2 => (self.point(-self.hx, self.hz), self.point(self.hx, self.hz)),
            _ => (self.point(-self.hx, -self.hz), self.point(self.hx, -self.hz)),
        }
    }

    /// The corners in order around it.
    fn corners(&self) -> [P; 4] {
        [self.point(-self.hx, -self.hz), self.point(self.hx, -self.hz), self.point(self.hx, self.hz), self.point(-self.hx, self.hz)]
    }

    fn local(&self, p: P) -> (f64, f64) {
        let d = [p[0] - self.c[0], p[1] - self.c[1]];
        let v = self.v();
        (d[0] * self.u[0] + d[1] * self.u[1], d[0] * v[0] + d[1] * v[1])
    }

    /// Inside, `margin` in from the sides.
    fn holds(&self, p: P, margin: f64) -> bool {
        let (a, b) = self.local(p);
        a.abs() <= self.hx - margin && b.abs() <= self.hz - margin
    }

    /// The point inside nearest `p`, `margin` in from the sides (at most half way in).
    fn clamp(&self, p: P, margin: f64) -> P {
        let (a, b) = self.local(p);
        let (mx, mz) = (margin.min(self.hx / 2.0), margin.min(self.hz / 2.0));
        self.point(a.clamp(-(self.hx - mx), self.hx - mx), b.clamp(-(self.hz - mz), self.hz - mz))
    }
}

/// A node's rectangle: grown in its own free space at the angle that gives the largest (its streets' axis, or the grid's: the
/// rectangle that fits best), intersections square.
fn grow_rect(g: &Grid, free: &Mask, owner: &[usize], clearance: &[f64], i: usize, s: &Seed, skel_mine: &[P]) -> Rect {
    let c = g.centre(s.cell);
    let pca = principal_axis(skel_mine).map_or(0.0, |u| u[1].atan2(u[0]));
    let angles = [
        pca,
        pca + std::f64::consts::FRAC_PI_4,
        0.0,
        std::f64::consts::FRAC_PI_8,
        std::f64::consts::FRAC_PI_4,
        3.0 * std::f64::consts::FRAC_PI_8,
    ];
    let (square, max) = match s.kind {
        NodeKind::Intersection => (true, (0.9 * clearance[s.cell]).clamp(5.0, 12.0)),
        NodeKind::Entry => (false, 16.0),
        NodeKind::Area => (false, 40.0),
    };

    let fits = |r: &Rect| {
        let (mut n, mut ok) = (0usize, 0usize);
        let (sa, sb) = ((r.hx / 2.0).ceil() as i32, (r.hz / 2.0).ceil() as i32);
        for a in -sa..=sa {
            for b in -sb..=sb {
                let p = r.point(f64::from(a) / f64::from(sa.max(1)) * r.hx, f64::from(b) / f64::from(sb.max(1)) * r.hz);
                n += 1;
                if g.at(p).is_some_and(|k| free[k] && (owner[k] == i || owner[k] == usize::MAX)) {
                    ok += 1;
                }
            }
        }

        ok as f64 >= 0.95 * n as f64
    };

    let mut best: Option<Rect> = None;
    for a in angles {
        let u = [a.cos(), a.sin()];
        let mut r = Rect { c, u, hx: 4.0, hz: 4.0 };
        let (mut grow_x, mut grow_z) = (true, true);
        while grow_x || grow_z {
            if square {
                let t = Rect { hx: r.hx + 1.0, hz: r.hz + 1.0, ..r };
                if t.hx <= max && fits(&t) {
                    r = t
                } else {
                    break;
                }
                continue;
            }

            if grow_x {
                let t = Rect { hx: r.hx + 1.0, ..r };
                if t.hx <= max && fits(&t) { r = t } else { grow_x = false }
            }

            if grow_z {
                let t = Rect { hz: r.hz + 1.0, ..r };
                if t.hz <= max && fits(&t) { r = t } else { grow_z = false }
            }
        }

        if best.is_none_or(|b| r.hx * r.hz > b.hx * b.hz + 1e-9) {
            best = Some(r);
        }
    }

    best.unwrap_or(Rect { c, u: [1.0, 0.0], hx: 4.0, hz: 4.0 })
}

fn principal_axis(pts: &[P]) -> Option<P> {
    if pts.len() < 3 {
        return None;
    }

    let n = pts.len() as f64;
    let m = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
    let (mut sxx, mut sxz, mut szz) = (0.0, 0.0, 0.0);
    for p in pts {
        let (x, z) = (p[0] - m[0], p[1] - m[1]);
        sxx += x * x;
        sxz += x * z;
        szz += z * z;
    }

    let a = 0.5 * (2.0 * sxz).atan2(sxx - szz);
    Some([a.cos(), a.sin()])
}

/// The largest rectangle grown from a point (a unit a side at a time, each side until it cannot) whose every point is `ok`: at the
/// angle `u` and every 7.5 degrees round. Grown from the rectangle round the point and the `anchors` where one at some angle is all
/// `ok` (it holds them), else from the point (the nearest `ok` point within 8 units when it is not). `None` without one.
fn largest_box(c: P, anchors: &[P], u: P, ok: &dyn Fn(P) -> bool) -> Option<Rect> {
    let a0 = u[1].atan2(u[0]);
    // A seed on blocked ground (a small building the free ground was filled over): from the nearest free point.
    let c = if ok(c) {
        c
    } else {
        (1..=8)
            .flat_map(|r| (0..16).map(move |k| (f64::from(r), f64::from(k) * std::f64::consts::PI / 8.0)))
            .map(|(r, a)| [c[0] + r * a.cos(), c[1] + r * a.sin()])
            .find(|&p| ok(p))?
    };
    // A rectangle at angle a round points: (all of it ok, it).
    let around = |a: f64, pts: &[P]| -> Option<Rect> {
        let (u, v) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in pts {
            let l = [p[0] * u[0] + p[1] * u[1], p[0] * v[0] + p[1] * v[1]];
            lo = [lo[0].min(l[0] - 0.5), lo[1].min(l[1] - 0.5)];
            hi = [hi[0].max(l[0] + 0.5), hi[1].max(l[1] + 0.5)];
        }

        let m = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let r = Rect { c: [u[0] * m[0] + v[0] * m[1], u[1] * m[0] + v[1] * m[1]], u, hx: (hi[0] - lo[0]) / 2.0, hz: (hi[1] - lo[1]) / 2.0 };
        let all_ok = {
            let (sa, sb) = (r.hx.ceil().max(1.0) as i32, r.hz.ceil().max(1.0) as i32);
            (-sa..=sa).all(|i| (-sb..=sb).all(|j| ok(r.point(f64::from(i) / f64::from(sa) * r.hx, f64::from(j) / f64::from(sb) * r.hz))))
        };
        all_ok.then_some(r)
    };

    let mut with: Vec<P> = vec![c];
    with.extend_from_slice(anchors);
    let mut best: Option<(bool, Rect)> = None;
    for step in 0..=12 {
        let a = a0 + f64::from(step) * std::f64::consts::PI / 24.0;
        let (holds, start) = match around(a, &with) {
            Some(r) => (true, r),
            None => match around(a, &[c]) {
                Some(r) => (anchors.is_empty(), r),
                None => continue,
            },
        };

        let r = grow_alone(start, ok);
        let better = match best {
            None => true,
            Some((h, b)) => (holds && !h) || (holds == h && r.hx * r.hz > b.hx * b.hz + 1e-9),
        };
        if better {
            best = Some((holds, r));
        }
    }

    best.map(|(_, r)| r)
}

/// A rectangle grown a unit a side at a time, each side until the points of its new edge are not all `ok`.
fn grow_alone(mut r: Rect, ok: &dyn Fn(P) -> bool) -> Rect {
    let mut open = [true; 4];
    while open.contains(&true) {
        for side in 0..4 {
            if !open[side] {
                continue;
            }

            let t = r.pushed(side, 1.0);
            let (a, b) = t.edge(side);
            let n = dist(a, b).ceil().max(1.0) as usize;
            let fits = (0..=n).all(|s| {
                let f = s as f64 / n as f64;
                ok([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f])
            });
            // No longer than `MAX_ASPECT` times its width (a small one may start long: the anchors' rectangle).
            let shaped = t.hx.max(t.hz) <= MAX_ASPECT * t.hx.min(t.hz) || t.hx.max(t.hz) <= r.hx.max(r.hz);
            if fits && shaped && t.hx < 2000.0 && t.hz < 2000.0 {
                r = t;
            } else {
                open[side] = false;
            }
        }
    }

    r
}

/// The free ground no node's Boundary and no street's corridor holds, in pieces at least 8 units wide and `OPEN_GROUND` big: each
/// piece's cells.
fn open_ground(g: &Grid, space: &Space, out: &Layout) -> Vec<Vec<usize>> {
    let mut held = g.mask();
    for n in out.nodes.iter().filter(|n| n.boundary.len() >= 3) {
        g.fill_polygon(&mut held, &n.boundary);
    }

    for e in out.edges.iter().filter(|e| e.sides.len() == 2) {
        let mut c = e.sides[0].clone();
        c.extend(e.sides[1].iter().rev());
        if c.len() >= 3 {
            g.fill_polygon(&mut held, &c);
        }
    }

    let open: Mask = (0..g.len()).map(|k| space.free[k] && !held[k]).collect();
    let open = g.erode(&open, 4.0);
    let (label, sizes) = g.components(&open);
    let mut pieces: Vec<Vec<usize>> = vec![vec![]; sizes.len()];
    for (k, &l) in label.iter().enumerate() {
        if l != usize::MAX && (sizes[l] as f64) * g.cell * g.cell >= OPEN_GROUND {
            pieces[l].push(k);
        }
    }

    pieces.retain(|p| !p.is_empty());
    pieces
}

/// Whether a line crosses no node's ground (`owner`) but a's and b's.
fn only_through(g: &Grid, owner: &[usize], line: &[P], a: usize, b: usize) -> bool {
    resample(line, 1.0).iter().all(|&p| g.at(p).is_none_or(|k| owner[k] == usize::MAX || owner[k] == a || owner[k] == b))
}

/// An area connection's ends: the points of two rectangles that face each other (nearest), each 2 units inside its own.
fn facing(ra: &Rect, rb: &Rect) -> (P, P) {
    let mut qa = ra.clamp(rb.c, 2.0);
    let mut qb = rb.clamp(qa, 2.0);
    for _ in 0..4 {
        qa = ra.clamp(qb, 2.0);
        qb = rb.clamp(qa, 2.0);
    }

    (qa, qb)
}

/// Rectangles that overlap shrunk (the larger one) until none does: an edge's end in two rectangles goes to the last one the game reads.
fn separate(rects: &mut [Rect]) {
    for _ in 0..40 {
        let mut any = false;
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                if overlap(&rects[i], &rects[j]) {
                    any = true;
                    let k = if rects[i].hx * rects[i].hz >= rects[j].hx * rects[j].hz { i } else { j };
                    rects[k].hx = (rects[k].hx * 0.85).max(2.0);
                    rects[k].hz = (rects[k].hz * 0.85).max(2.0);
                }
            }
        }

        if !any {
            return;
        }
    }
}

/// Separating axes.
fn overlap(a: &Rect, b: &Rect) -> bool {
    let (ca, cb) = (a.corners(), b.corners());
    for axis in [a.u, a.v(), b.u, b.v()] {
        let proj = |cs: &[P; 4]| {
            cs.iter().map(|p| p[0] * axis[0] + p[1] * axis[1]).fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)))
        };
        let (pa, pb) = (proj(&ca), proj(&cb));
        if pa.1 < pb.0 || pb.1 < pa.0 {
            return false;
        }
    }

    true
}

/// The outline of a set of cells grown by `grow`: its largest outer loop, simplified, worked on a window around the cells. The cells
/// are opened by `open` first (slivers and tendrils narrower than twice that taken off), those of `keep` (a node's rectangle) kept
/// whatever their width; the growth is kept off the cells of `keep_out` (a Boundary stops at the no-go regions' and the walls' edges).
fn local_outline_opened(g: &Grid, cells: &[usize], keep: &[usize], open: f64, grow: f64, keep_out: Option<&Mask>) -> Vec<P> {
    if cells.is_empty() {
        return vec![];
    }

    let (mut i0, mut j0, mut i1, mut j1) = (usize::MAX, usize::MAX, 0, 0);
    for &k in cells {
        let (i, j) = (k % g.w, k / g.w);
        (i0, j0, i1, j1) = (i0.min(i), j0.min(j), i1.max(i), j1.max(j));
    }

    let m = (grow / g.cell).ceil() as usize + 3;
    let (i0, j0) = (i0.saturating_sub(m), j0.saturating_sub(m));
    let (i1, j1) = ((i1 + m).min(g.w - 1), (j1 + m).min(g.h - 1));
    let lg = Grid { x0: g.x0 + i0 as f64 * g.cell, z0: g.z0 + j0 as f64 * g.cell, cell: g.cell, w: i1 - i0 + 1, h: j1 - j0 + 1 };
    let mut lm = lg.mask();
    for &k in cells {
        let (i, j) = (k % g.w, k / g.w);
        if (i0..=i1).contains(&i) && (j0..=j1).contains(&j) {
            lm[(j - j0) * lg.w + (i - i0)] = true;
        }
    }

    if open > 0.0 {
        lm = lg.dilate(&lg.erode(&lm, open), open).into_iter().zip(&lm).map(|(a, &b)| a && b).collect();
        for &k in keep {
            let (i, j) = (k % g.w, k / g.w);
            if (i0..=i1).contains(&i) && (j0..=j1).contains(&j) {
                lm[(j - j0) * lg.w + (i - i0)] = true;
            }
        }
    }

    let mut grown = lg.dilate(&lm, grow);
    if let Some(out) = keep_out {
        for (l, cell) in grown.iter_mut().enumerate() {
            let k = (j0 + l / lg.w) * g.w + i0 + l % lg.w;
            *cell &= lm[l] || !out[k];
        }
    }

    outer_loop(&lg, &grown, 1.5)
}

/// One node's Boundary for the ground as it is (the editor's *Adjust the Boundary*), as `generate` makes each node's: the free ground
/// (no no-go region, steep ground, building, fort piece or sea) nearest to it along the ground, within `reach` from its centre (scene
/// units; `None`: the generator's, `reach`, from the room around its centre; at least its rectangle's half diagonal), with its
/// rectangle, grown 3 units onto the faces of what is around it. The other nodes (`others`) bound it: one with a Boundary of its own
/// (3 points or more) by that Boundary, which it comes up to and stops at as at a no-go region, leaving the ground hidden behind it from
/// its centre (it never goes round it); one without, by the ground nearer to it. Its growth stops at the no-go regions' and the other
/// Boundaries' edges. Empty when its rectangle is not one.
pub fn node_boundary(input: &Input, node: &Node, others: &[Node], reach: Option<f64>) -> Vec<P> {
    let centre = |n: &Node| [n.bbox.iter().map(|p| p[0]).sum::<f64>() / 4.0, n.bbox.iter().map(|p| p[1]).sum::<f64>() / 4.0];
    let half_diagonal = |n: &Node| {
        let c = centre(n);
        n.bbox.iter().map(|&p| dist(p, c)).fold(0.0, f64::max)
    };

    let c = centre(node);
    if half_diagonal(node) < CELL {
        return vec![];
    }

    // A grid around it: its reach and the nodes near enough to share its ground.
    let most = reach.unwrap_or(half_diagonal(node) + BOUNDARY_MARGIN).max(half_diagonal(node) + CELL);
    let span = most * 2.0 + 20.0;
    // Not clamped to the map's bounds (a tile without its database entry has none worth the name).
    let g = Grid::new([c[0] - span, c[1] - span], [c[0] + span, c[1] + span], CELL);
    if g.is_empty() {
        return vec![];
    }

    // What it may not go into, nor grow onto: the no-go regions, the walls and the other nodes' Boundaries; the faces it is capped
    // between (what blocks of the ground itself).
    let (mut blocked, mut keep_out) = blocked_ground(input, &g);
    let to_face = g.distance(&blocked);
    for o in others.iter().filter(|o| o.boundary.len() >= 3) {
        g.fill_polygon(&mut keep_out, &o.boundary);
        g.fill_polygon(&mut blocked, &o.boundary);
    }

    // Its own rectangle is its own, whatever is under it; the other nodes without a Boundary take the ground nearer to them.
    let mut free: Mask = blocked.iter().map(|&b| !b).collect();
    let mine = g.polygon_cells(&node.bbox);
    for &k in &mine {
        free[k] = true;
        keep_out[k] = false;
    }

    let clearance = g.distance(&blocked);
    let Some(k0) = g.at(c) else { return vec![] };
    let own = reach.unwrap_or(half_diagonal(node) + BOUNDARY_MARGIN).max(half_diagonal(node) + CELL);
    // A node without a Boundary has the ground nearer to it, within its reach (as the generator splits the ground).
    let mut sources = vec![(k0, own)];
    for o in others.iter().filter(|o| o.boundary.len() < 3) {
        let Some(k) = g.at(centre(o)) else { continue };
        for b in g.polygon_cells(&o.bbox) {
            free[b] = true;
        }

        sources.push((k, reach_of(o.kind, clearance[k]).max(half_diagonal(o) + CELL)));
    }

    // A node with one: this one comes up to it (they touch, as CA's neighbours do), and leaves the ground hidden behind it seen from
    // its centre, so that it never goes round it and holds it inside.
    let walls: Vec<(P, P)> = others
        .iter()
        .filter(|o| o.boundary.len() >= 3)
        .flat_map(|o| (0..o.boundary.len()).map(|i| (o.boundary[i], o.boundary[(i + 1) % o.boundary.len()])))
        .filter(|&(a, b)| crate::raster::seg_dist(c, a, b) <= own + span)
        .collect();
    let hidden = |k: usize| walls.iter().any(|&(a, b)| segments_cross(c, g.centre(k), a, b));

    let (owner, _) = g.geodesic_split(&free, &sources);
    let mut cells: Vec<usize> = (0..g.len()).filter(|&k| owner[k] == 0 && !hidden(k)).collect();
    let mine_cells = mine.clone();
    cells.extend(mine);

    // Grown onto the buildings' faces, not into what it is kept out of: a map's no-go regions are often drawn to ease the buildings'
    // line for the pathfinder, and the Boundary stops at their edge (as at the walls' and the other nodes'). Capped where it runs into
    // a street.
    let outline = local_outline_opened(&g, &cells, &mine_cells, SLIVER, 3.0, Some(&keep_out));
    let near = |p: P| g.at(p).is_none_or(|k| to_face[k] <= FACE_TOUCH);
    let clear = |p: P| g.at(p).is_some_and(|k| !blocked[k]);
    let free_of_others = |p: P| {
        others
            .iter()
            .filter(|o| o.boundary.len() >= 3)
            .all(|o| !inside(p, &o.boundary) || crate::raster::seg_dist_ring(p, &o.boundary) <= 1.0)
    };
    let laid = follow_faces(&simplify_loop(&cap_at_mouths(&outline, &node.bbox, &near, &clear), 0.5), &faces_of(input), &free_of_others, c);
    crate::raster::clean(&laid, true)
}

/// A Boundary capped where it runs into a street. A run of its sides whose middles are off every face (`near`: within `FACE_TOUCH` of
/// blocked ground) is open ground: a street's mouth, or the far end of a stretch down it. It is cut by the shortest chord from a point
/// on a face before it to one after, nearest the node, that misses the node's rectangle (`bbox`), stays on `clear` ground (but near its
/// ends, on the faces), crosses no other side and keeps the rectangle inside. Runs without such a chord stay.
pub(crate) fn cap_at_mouths(poly: &[P], bbox: &[P; 4], near: &dyn Fn(P) -> bool, clear: &dyn Fn(P) -> bool) -> Vec<P> {
    let centre = [bbox.iter().map(|p| p[0]).sum::<f64>() / 4.0, bbox.iter().map(|p| p[1]).sum::<f64>() / 4.0];
    let hits_box = |a: P, b: P| inside(a, bbox) || inside(b, bbox) || (0..4).any(|i| segments_cross(a, b, bbox[i], bbox[(i + 1) % 4]));
    let on_clear = |a: P, b: P| {
        let n = (dist(a, b) / 1.0).ceil().max(1.0) as usize;
        (0..=n).all(|s| {
            let t = s as f64 / n as f64;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            dist(p, a) <= FACE_TOUCH + 2.0 || dist(p, b) <= FACE_TOUCH + 2.0 || clear(p)
        })
    };

    let mut poly = poly.to_vec();
    // Runs tried and left as they are, and the chords made (their two ends), so that each is tried once.
    let mut kept: Vec<(P, P)> = vec![];
    for _ in 0..64 {
        let n = poly.len();
        if n < 4 {
            break;
        }

        let touch: Vec<bool> = poly.iter().map(|&p| near(p)).collect();
        // Side e (from point e to e + 1) is open when its middle is off the faces.
        let open: Vec<bool> = (0..n)
            .map(|e| {
                let (p, q) = (poly[e], poly[(e + 1) % n]);
                !near([(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0])
            })
            .collect();
        if open.iter().all(|&o| o) || !open.iter().any(|&o| o) {
            break;
        }

        // The first open run not tried yet: from point i (its first side's start) to point j (its last side's end).
        let mut run = None;
        for i in (0..n).filter(|&i| open[i] && !open[(i + n - 1) % n]) {
            let last = (0..n).map(|s| (i + s) % n).take_while(|&e| open[e]).last().unwrap_or(i);
            let j = (last + 1) % n;
            if !kept.contains(&(poly[i], poly[j])) {
                run = Some((i, j));
                break;
            }
        }

        let Some((i, j)) = run else { break };

        // The chords from the face points before it (back to the open run before) to those after (on to the next), 40 each way at
        // most, best first.
        let before: Vec<usize> =
            (0..40.min(n)).map(|s| (i + n - s) % n).take_while(|&a| a == i || !open[a]).filter(|&a| touch[a]).collect();
        let after: Vec<usize> =
            (0..40.min(n)).map(|s| (j + s) % n).take_while(|&b| b == j || !open[(b + n - 1) % n]).filter(|&b| touch[b]).collect();
        let mut chords: Vec<(f64, usize, usize)> = vec![];
        for &a in &before {
            for &b in &after {
                // At least one point taken out, three kept (b round to a).
                let between = (b + n - a) % n;
                if a == b || between < 2 || n + 1 - between < 3 {
                    continue;
                }

                let (pa, pb) = (poly[a], poly[b]);
                let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
                chords.push((dist(pa, pb) + 0.25 * dist(mid, centre), a, b));
            }
        }

        chords.sort_by(|x, y| x.0.total_cmp(&y.0));
        let cut = chords.into_iter().find_map(|(_, a, b)| {
            let (pa, pb) = (poly[a], poly[b]);
            if hits_box(pa, pb) || !on_clear(pa, pb) {
                return None;
            }

            // No other side crossed.
            let crosses = (0..n).any(|e| {
                let f = (e + 1) % n;
                e != a && f != a && e != b && f != b && segments_cross(pa, pb, poly[e], poly[f])
            });
            if crosses {
                return None;
            }

            let mut rest = vec![];
            let mut k = b;
            loop {
                rest.push(poly[k]);
                if k == a {
                    break;
                }

                k = (k + 1) % n;
            }

            inside(centre, &rest).then_some((rest, pa, pb))
        });

        // A chord made is open ground too: it stays.
        match cut {
            Some((rest, pa, pb)) => {
                poly = rest;
                kept.push((pa, pb));
            }
            None => kept.push((poly[i], poly[j])),
        }
    }

    straighten_open(&poly, near, clear)
}

/// The runs of a Boundary's sides off the faces (borders with other nodes over open ground, raster steps) straightened: each run's
/// points simplified with `OPEN_TOLERANCE`, a shortcut taken only on `clear` ground.
fn straighten_open(poly: &[P], near: &dyn Fn(P) -> bool, clear: &dyn Fn(P) -> bool) -> Vec<P> {
    let n = poly.len();
    if n < 4 {
        return poly.to_vec();
    }

    let open: Vec<bool> = (0..n)
        .map(|e| {
            let (p, q) = (poly[e], poly[(e + 1) % n]);
            !near([(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0])
        })
        .collect();
    let Some(start) = (0..n).find(|&e| !open[e]) else { return poly.to_vec() };
    let ok = |a: P, b: P| {
        let m = dist(a, b).ceil().max(1.0) as usize;
        (0..=m).all(|s| {
            let t = s as f64 / m as f64;
            clear([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
        })
    };

    // Walked from a side on a face: each open run (its points from its first side's start to its last side's end) simplified.
    let mut out: Vec<P> = vec![];
    let mut e = start;
    let mut walked = 0;
    while walked < n {
        if !open[e] {
            out.push(poly[e]);
            e = (e + 1) % n;
            walked += 1;
            continue;
        }

        let mut run = vec![poly[e]];
        while walked < n && open[e] {
            e = (e + 1) % n;
            walked += 1;
            run.push(poly[e]);
        }

        let simple = simplify_clear(&run, OPEN_TOLERANCE, &ok);
        // Its last point is the next side's start, pushed with it.
        out.extend_from_slice(&simple[..simple.len() - 1]);
    }

    if out.len() >= 3 { out } else { poly.to_vec() }
}

/// A Boundary laid on the outlines it runs along (`faces`: the no-go regions, the fort pieces, the steep ground; closed rings), not
/// near them: each point within `FOLLOW` of one goes onto it, and between two points on the same outline the Boundary follows the
/// outline's own corners, the short way round (when that way is not much longer than the straight line: a cut across a street's
/// mouth between two faces of one block stays a cut). Nothing is laid where `ok` does not hold (another Boundary's ground); the
/// Boundary stays as it was if laying it would leave out `centre` (its rectangle's) or half its area.
pub(crate) fn follow_faces(poly: &[P], faces: &[Vec<P>], ok: &dyn Fn(P) -> bool, centre: P) -> Vec<P> {
    let n = poly.len();
    if n < 3 {
        return poly.to_vec();
    }

    // Each ring's bounds and its sides' lengths from its first point.
    let rings: Vec<(&Vec<P>, P, P, Vec<f64>)> = faces
        .iter()
        .filter(|r| r.len() >= 3)
        .map(|r| {
            let lo = r.iter().fold([f64::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
            let hi = r.iter().fold([f64::MIN; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
            let mut at = vec![0.0];
            for i in 0..r.len() {
                at.push(at[i] + dist(r[i], r[(i + 1) % r.len()]));
            }

            (r, lo, hi, at)
        })
        .collect();

    // Each point's place on the nearest outline within reach: (ring, distance along it, the point on it).
    let place = |p: P| -> Option<(usize, f64, P)> {
        let mut best: Option<(f64, usize, f64, P)> = None;
        for (ri, (r, lo, hi, at)) in rings.iter().enumerate() {
            if p[0] < lo[0] - FOLLOW || p[1] < lo[1] - FOLLOW || p[0] > hi[0] + FOLLOW || p[1] > hi[1] + FOLLOW {
                continue;
            }

            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                let l2 = dx * dx + dz * dz;
                let t = if l2 > 1e-12 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let q = [a[0] + dx * t, a[1] + dz * t];
                let d = dist(p, q);
                if d <= FOLLOW && best.is_none_or(|x| d < x.0) {
                    best = Some((d, ri, at[i] + t * l2.sqrt(), q));
                }
            }
        }

        // Not where another Boundary is (`ok`).
        best.filter(|x| ok(x.3)).map(|(_, r, s, q)| (r, s, q))
    };

    let mut placed: Vec<Option<(usize, f64, P)>> = poly.iter().map(|&p| place(p)).collect();
    let side_ok = |p: P, q: P| {
        let m = dist(p, q).ceil().max(1.0) as usize;
        (0..=m).all(|s| {
            let t = s as f64 / m as f64;
            ok([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
        })
    };

    // Laid; a side that crosses another Boundary's ground puts the points it comes from back as they were, until none does.
    let mut out: Vec<P> = vec![];
    for _ in 0..8 {
        // Each point with the point of `poly` it comes from.
        let mut laid: Vec<(P, usize)> = vec![];
        for i in 0..n {
            let j = (i + 1) % n;
            laid.push((placed[i].map_or(poly[i], |x| x.2), i));
            let (Some((ri, si, qi)), Some((rj, sj, qj))) = (placed[i], placed[j]) else { continue };
            if ri != rj {
                continue;
            }

            // The outline's corners between them, the short way round.
            let (r, _, _, at) = &rings[ri];
            let total = at[r.len()];
            let fwd = (sj - si).rem_euclid(total);
            let (len, forward) = if fwd <= total - fwd { (fwd, true) } else { (total - fwd, false) };
            if len > 1.5 * dist(qi, qj) + 4.0 {
                continue;
            }

            let key = |k: usize| if forward { (at[k] - si).rem_euclid(total) } else { (si - at[k]).rem_euclid(total) };
            let mut corners: Vec<usize> = (0..r.len()).filter(|&k| key(k) > 1e-6 && key(k) < len - 1e-6).collect();
            corners.sort_by(|&a, &b| key(a).total_cmp(&key(b)));
            laid.extend(corners.into_iter().map(|k| (r[k], i)));
        }

        let mut bad = vec![];
        for k in 0..laid.len() {
            let ((p, a), (q, b)) = (laid[k], laid[(k + 1) % laid.len()]);
            let moved = |i: usize| placed[i].is_some();
            if (moved(a) || moved(b) || a != b) && !side_ok(p, q) {
                bad.extend([a, b, (b + 1) % n]);
            }
        }

        out = laid.into_iter().map(|(p, _)| p).collect();
        bad.retain(|&i| placed[i].is_some());
        if bad.is_empty() {
            break;
        }

        for i in bad {
            placed[i] = None;
        }
    }

    out.dedup_by(|a, b| dist(*a, *b) < 0.05);
    if out.len() >= 2 && dist(out[0], out[out.len() - 1]) < 0.05 {
        out.pop();
    }

    // Kept as it was when that would lose the node (its rectangle's centre) or most of its ground (a node squeezed against a face).
    let kept = out.len() >= 3 && inside(centre, &out) && area2(&out).abs() >= 0.5 * area2(poly).abs();
    if kept { out } else { poly.to_vec() }
}

/// The outlines a Boundary is laid on: the no-go regions, the steep ground and the fort pieces' outlines (footprints, platforms).
fn faces_of(input: &Input) -> Vec<Vec<P>> {
    let mut faces: Vec<Vec<P>> = input.nogo.clone();
    faces.extend(input.steep.iter().cloned());
    for w in &input.walls {
        faces.extend(w.footprint.iter().cloned());
    }

    faces
}

/// Whether segments a-b and p-q cross (touching ends count).
fn segments_cross(a: P, b: P, p: P, q: P) -> bool {
    let side = |o: P, x: P, y: P| (x[0] - o[0]) * (y[1] - o[1]) - (x[1] - o[1]) * (y[0] - o[0]);
    let (d1, d2, d3, d4) = (side(p, q, a), side(p, q, b), side(a, b, p), side(a, b, q));
    ((d1 > 0.0) != (d2 > 0.0) || d1 == 0.0 || d2 == 0.0) && ((d3 > 0.0) != (d4 > 0.0) || d3 == 0.0 || d4 == 0.0)
}

/// The blocked ground around a place, as a node's Boundary and a street's sides see it: the no-go regions, the buildings, the steep
/// ground, the fort pieces and the sea; and the no-go regions with the fort pieces (what a Boundary is not grown onto: it stops on the
/// walls' faces).
fn blocked_ground(input: &Input, g: &Grid) -> (Mask, Mask) {
    let mut nogo = g.mask();
    for p in &input.nogo {
        g.fill_polygon(&mut nogo, p);
    }

    let mut blocked = nogo.clone();
    for p in &input.obstacles {
        g.fill_polygon(&mut blocked, p);
    }

    for (b, s) in blocked.iter_mut().zip(even_odd(g, &input.steep)) {
        *b |= s;
    }

    let mut stop = nogo;
    for w in &input.walls {
        for r in &w.footprint {
            g.fill_polygon(&mut blocked, r);
            g.fill_polygon(&mut stop, r);
        }

        for k in line_cells(g, &w.walkway, 3.0) {
            blocked[k] = true;
            stop[k] = true;
        }
    }

    if let Some(sea) = &input.sea {
        for (k, b) in blocked.iter_mut().enumerate() {
            *b |= sea.at(g.centre(k));
        }
    }

    (blocked, stop)
}

/// How far a fitted street's side goes from its line to the nearest face (units): as far as the generator's (all the free ground between
/// the nodes is the street's, user 2026-11-10; in open ground it gets wide).
pub const STREET_SIDE_MAX: f64 = 80.0;

/// The two sides of a street (the editor's *Fit the street boundaries*), much as `generate` makes each street's: along its line (`line`,
/// its Street: from inside `a`'s rectangle to inside `b`'s) where it is in neither node's Boundary (their rectangles for one without),
/// each side at the corridor's face (the no-go regions, buildings, fort pieces, steep ground, sea and the nodes' Boundaries, the two it
/// joins too; the nearest, at most [`STREET_SIDE_MAX`] out), smoothed, each end ticked into the node's Boundary. `None` without a
/// corridor.
pub fn street_sides(input: &Input, line: &[P], a: &Node, b: &Node, others: &[Node]) -> Option<[Vec<P>; 2]> {
    street_sides_raw(input, line, a, b, others).map(|sides| sides.map(|s| crate::raster::clean(&s, false)))
}

/// [`street_sides`] before they are made clean for the engine.
fn street_sides_raw(input: &Input, line: &[P], a: &Node, b: &Node, others: &[Node]) -> Option<[Vec<P>; 2]> {
    if line.len() < 2 {
        return None;
    }

    // A grid around the line and its nodes, 80 units out.
    let pts = line.iter().chain(&a.bbox).chain(&b.bbox);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in pts {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }

    // Not clamped to the map's bounds (a tile without its database entry has none worth the name: the grid was a cell).
    let g = Grid::new([lo[0] - 100.0, lo[1] - 100.0], [hi[0] + 100.0, hi[1] + 100.0], CELL);
    if g.is_empty() {
        return None;
    }

    // The sides stop at the other nodes' Boundaries and at the two it joins (not across their open ground).
    let (mut blocked, _) = blocked_ground(input, &g);
    for o in others.iter().chain([a, b]).filter(|o| o.boundary.len() >= 3) {
        g.fill_polygon(&mut blocked, &o.boundary);
    }

    let free: Mask = blocked.iter().map(|&b| !b).collect();

    // The corridor: the line, every unit, where it is in neither node (their Boundary, or rectangle).
    let path = resample(line, 1.0);
    let within = |n: &Node, p: P| if n.boundary.len() >= 3 { inside(p, &n.boundary) } else { inside(p, &n.bbox) };
    let ia = path.iter().rposition(|&p| within(a, p)).map_or(0, |i| i + 1);
    let ib = path.iter().position(|&p| within(b, p)).map_or(path.len() - 1, |i| i.saturating_sub(1));
    if ib <= ia + 1 {
        return None;
    }

    // The street's walkable ground, outlined; else (no outline that runs from one node to the other) the sides marched out from the line.
    if let Some(sides) = corridor_outline_sides(&g, &free, &path, (ia, ib), a, b) {
        return Some(sides);
    }

    // Marched every unit: where the corridor opens beside a face, one march goes far out and the next stops at the face, and the side
    // between them crosses no more than a unit of it.
    let corridor = &path[ia..=ib];
    let mut sides = [vec![], vec![]];
    for i in 0..corridor.len() {
        let (p0, p1) = (corridor[i.saturating_sub(3)], corridor[(i + 3).min(corridor.len() - 1)]);
        let t = [p1[0] - p0[0], p1[1] - p0[1]];
        let l = t[0].hypot(t[1]);
        if l > 1e-9 {
            let n = [-t[1] / l, t[0] / l];
            for (s, side) in [1.0, -1.0].into_iter().zip(sides.iter_mut()) {
                side.push(march(&g, &free, corridor[i], [n[0] * s, n[1] * s], STREET_SIDE_MAX));
            }
        }
    }

    let clear = |p: P, q: P| clear_of_faces(&g, &free, p, q);
    let mut out = [vec![], vec![]];
    for (side, o) in sides.into_iter().zip(out.iter_mut()) {
        if side.len() < 2 {
            return None;
        }

        // Smoothed where that keeps it on the walkable ground: averaged across a jump to a face, a point went into the building.
        let mut smoothed = smooth(&side);
        for i in 0..smoothed.len() {
            if !clear(smoothed[i], smoothed[i]) {
                smoothed[i] = side[i];
            }
        }

        for i in 1..smoothed.len() {
            if !clear(smoothed[i - 1], smoothed[i]) {
                (smoothed[i - 1], smoothed[i]) = (side[i - 1], side[i]);
            }
        }

        let mut s = simplify_clear(&smoothed, 2.0, &clear);
        let (start, end) = (seal(s[0], a), seal(s[s.len() - 1], b));
        s.splice(0..0, start.into_iter().rev());
        s.extend(end);
        *o = s;
    }

    Some(out)
}

/// A street's two sides from its walkable ground (`street_sides`): the free ground reachable from its line between the two nodes'
/// Boundaries (within [`STREET_SIDE_MAX`] of that stretch of it, `ia..=ib`; the nodes' Boundaries are not free), its outline split
/// where it runs along each node's Boundary: the two stretches between are the sides, each run from `a` to `b` and its ends joined to
/// the Boundaries (`seal`). So all the walkable ground between the nodes is the street's: marched out every few units from the line, a
/// side left gaps where a march was cut short (by a Boundary's cell next to the line), and the ground beside them was walkable but in
/// nothing. `None` when the outline does not touch both Boundaries once each.
fn corridor_outline_sides(g: &Grid, free: &Mask, path: &[P], (ia, ib): (usize, usize), a: &Node, b: &Node) -> Option<[Vec<P>; 2]> {
    if a.boundary.len() < 3 || b.boundary.len() < 3 {
        return None;
    }

    // The free ground within reach of the line between the Boundaries (the corridor: not of the line inside the nodes, but whatever
    // part of it is nearest; ground past a Boundary's crossing beside the node is the street's too, up to where a face meets it).
    let corridor = &path[ia..=ib];
    let pass: Mask = (0..g.len())
        .map(|k| {
            let c = g.centre(k);
            free[k] && corridor.iter().step_by(2).any(|&q| dist(c, q) <= STREET_SIDE_MAX)
        })
        .collect();
    let seeds = path[ia..=ib].iter().filter_map(|&p| g.at(p)).filter(|&k| pass[k]).collect::<Vec<_>>();
    if seeds.is_empty() {
        return None;
    }

    let region = g.flood(&pass, seeds);
    let outline = outer_loop(g, &region, 1.0);
    let n = outline.len();
    if n < 4 {
        return None;
    }

    // Which node's Boundary each outline point runs along (within a cell and a half of it), if any.
    let edge_dist = |p: P, poly: &[P]| {
        (0..poly.len()).map(|i| crate::raster::seg_dist(p, poly[i], poly[(i + 1) % poly.len()])).fold(f64::MAX, f64::min)
    };
    let reach = CELL * 1.75;
    let mut label = outline
        .iter()
        .map(|&p| {
            if edge_dist(p, &a.boundary) <= reach {
                1u8
            } else if edge_dist(p, &b.boundary) <= reach {
                2
            } else {
                0
            }
        })
        .collect::<Vec<_>>();

    // A point or two off a Boundary between two stretches along it (a notch of it) are along it too.
    for gap in [1usize, 2] {
        for i in 0..n {
            let (before, after) = (label[(i + n - 1) % n], label[(i + gap) % n]);
            if before != 0 && before == after && (0..gap).all(|k| label[(i + k) % n] == 0) {
                for k in 0..gap {
                    label[(i + k) % n] = before;
                }
            }
        }
    }

    // The loop from the first point after a's run: a's run, a side, b's run, the other side; once each.
    let start = (0..n).find(|&i| label[i] == 1 && label[(i + 1) % n] != 1)?;
    let mut runs: Vec<(u8, Vec<P>)> = vec![];
    for k in 1..=n {
        let i = (start + k) % n;
        match runs.last_mut() {
            Some((l, pts)) if *l == label[i] => pts.push(outline[i]),
            _ => runs.push((label[i], vec![outline[i]])),
        }
    }

    let kinds = runs.iter().map(|r| r.0).collect::<Vec<_>>();
    if kinds != [0, 2, 0, 1] {
        return None;
    }

    // Each side with the run ends it joins (the last of a's run before it, the first of b's after), from a to b.
    let a_end = *runs[3].1.last()?;
    let b_first = *runs[1].1.first()?;
    let b_end = *runs[1].1.last()?;
    let a_first = *runs[3].1.first()?;
    let mut one = vec![a_end];
    one.extend(&runs[0].1);
    one.push(b_first);
    let mut two = vec![b_end];
    two.extend(&runs[2].1);
    two.push(a_first);
    two.reverse();

    let mut out = [vec![], vec![]];
    for (side, o) in [one, two].into_iter().zip(out.iter_mut()) {
        // The cells' stairs taken out (a cell's size: the faces are followed within it), never across a face's corner.
        let mut s = simplify_clear(&side, CELL, &|p, q| clear_of_faces(g, free, p, q));
        if s.len() < 2 {
            return None;
        }

        let (first, last) = (seal(s[0], a), seal(s[s.len() - 1], b));
        s.splice(0..0, first.into_iter().rev());
        s.extend(last);
        *o = s;
    }

    Some(out)
}

/// A fitted street side's end joined to a node (`street_sides`): to the nearest point of its Boundary, then a short way inside it across
/// that edge, so that the side meets the Boundary where it reaches it and nothing walkable is left between them (ticked towards the
/// node's centre, as the generator's, both sides met near the line and left a wedge on each side). Without a Boundary: `tick`.
fn seal(end: P, node: &Node) -> Vec<P> {
    let b = &node.boundary;
    if b.len() < 3 {
        return vec![tick(end, node)];
    }

    // The nearest point of the Boundary's outline, and its edge.
    let mut best = (f64::MAX, end, [0.0, 0.0]);
    for i in 0..b.len() {
        let (p, q) = (b[i], b[(i + 1) % b.len()]);
        let d = [q[0] - p[0], q[1] - p[1]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        let t = if l2 > 1e-12 { (((end[0] - p[0]) * d[0] + (end[1] - p[1]) * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let c = [p[0] + d[0] * t, p[1] + d[1] * t];
        let dist = (end[0] - c[0]).hypot(end[1] - c[1]);
        if dist < best.0 {
            best = (dist, c, d);
        }
    }

    // A step inside across that edge (its normal towards the inside), else towards the centre.
    let (_, on, d) = best;
    let l = d[0].hypot(d[1]).max(1e-9);
    for n in [[-d[1] / l, d[0] / l], [d[1] / l, -d[0] / l]] {
        let q = [on[0] + n[0] * 2.0, on[1] + n[1] * 2.0];
        if inside(q, b) {
            return vec![on, q];
        }
    }

    vec![on, tick(on, node)]
}

/// [`reach`], a clearance that is not one (no obstacle near) taken as a large one.
fn reach_of(kind: NodeKind, clearance: f64) -> f64 {
    reach(kind, clearance.min(1e6))
}

/// A street from node a to node b along `path` (cells from a's seed to b's).
fn street(g: &Grid, boxes: &[Rect], a: usize, b: usize, path: &[usize]) -> Option<Edge> {
    let pts: Vec<P> = path.iter().map(|&k| g.centre(k)).collect();

    // The line: from deep enough in a's rectangle to deep enough in b's.
    let (ra, rb) = (&boxes[a], &boxes[b]);
    let deep = |r: &Rect| (0.3 * r.hx.min(r.hz)).min(4.0);
    let ka = pts.iter().rposition(|&p| ra.holds(p, deep(ra))).unwrap_or(0);
    let kb = pts.iter().position(|&p| rb.holds(p, deep(rb))).unwrap_or(pts.len() - 1);
    if kb <= ka {
        // The rectangles meet along the way: an area connection across.
        let (qa, qb) = facing(ra, rb);
        return Some(Edge { kind: EdgeKind::AreaConnection, line: vec![qa, qb], sides: vec![], nodes: Some((a, b)) });
    }

    let mut line = simplify(&pts[ka..=kb], 1.0);
    if line.len() < 2 {
        line = vec![pts[ka], pts[kb]];
    }

    // Its sides are fitted once every node has its shape (`street_sides`).
    Some(Edge { kind: EdgeKind::Street, line, sides: vec![], nodes: Some((a, b)) })
}

/// From p along d through free cells: the last free point (at most `max` away).
fn march(g: &Grid, free: &Mask, p: P, d: P, max: f64) -> P {
    let mut last = p;
    let mut t = 0.0;
    while t <= max {
        let q = [p[0] + d[0] * t, p[1] + d[1] * t];
        if !g.at(q).is_some_and(|k| free[k]) {
            break;
        }

        last = q;
        t += 1.0;
    }

    last
}

/// Whether the segment p..q stays on walkable ground (`free`) give or take half a cell: a fitted side runs along the faces, on the cells'
/// edges, and may touch them but not cut into what they bound. Off the grid counts as walkable.
fn clear_of_faces(g: &Grid, free: &Mask, p: P, q: P) -> bool {
    let h = CELL * 0.5;
    let near = |s: P| {
        [[0.0, 0.0], [h, 0.0], [-h, 0.0], [0.0, h], [0.0, -h]].iter().any(|o| g.at([s[0] + o[0], s[1] + o[1]]).is_none_or(|k| free[k]))
    };
    let n = (dist(p, q) / h).ceil().max(1.0) as usize;
    (0..=n).all(|i| {
        let t = i as f64 / n as f64;
        near([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
    })
}

/// [`simplify`] whose shortcuts stay clear (`clear`): a stretch whose points are all within `tol` of its chord but whose chord is not
/// clear is split further. Two neighbouring points are kept as they are.
fn simplify_clear(line: &[P], tol: f64, clear: &dyn Fn(P, P) -> bool) -> Vec<P> {
    if line.len() <= 2 {
        return line.to_vec();
    }

    let mut keep = vec![false; line.len()];
    keep[0] = true;
    keep[line.len() - 1] = true;
    let mut stack = vec![(0usize, line.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }

        let (mut far, mut at) = (0.0, (a + b) / 2);
        for i in a + 1..b {
            let d = crate::raster::seg_dist(line[i], line[a], line[b]);
            if d > far {
                (far, at) = (d, i);
            }
        }

        if far > tol || !clear(line[a], line[b]) {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }

    line.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// A side's points averaged with their neighbours (the faces are jagged on the raster).
fn smooth(pts: &[P]) -> Vec<P> {
    (0..pts.len())
        .map(|i| {
            if i == 0 || i + 1 == pts.len() {
                return pts[i];
            }

            let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
            [(a[0] + 2.0 * b[0] + c[0]) / 4.0, (a[1] + 2.0 * b[1] + c[1]) / 4.0]
        })
        .collect()
}

/// A side's end turned into the node: 4 units towards its centre, further until inside its Boundary.
fn tick(end: P, node: &Node) -> P {
    let d = [node.centre[0] - end[0], node.centre[1] - end[1]];
    let l = d[0].hypot(d[1]).max(1e-9);
    let mut t = 4.0f64.min(l);
    loop {
        let q = [end[0] + d[0] / l * t, end[1] + d[1] / l * t];
        if node.boundary.len() < 3 || inside(q, &node.boundary) || t >= l {
            return q;
        }

        t = (t + 2.0).min(l);
    }
}

fn graph_parts(n: usize, joined: &BTreeSet<(usize, usize)>) -> usize {
    let l = graph_labels(n, joined);
    (0..n).filter(|&x| l[x] == x).count()
}

/// Each node's part of the graph (a node of it).
fn graph_labels(n: usize, joined: &BTreeSet<(usize, usize)>) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }

        x
    }

    for &(a, b) in joined {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }

    (0..n).map(|x| find(&mut parent, x)).collect()
}

/// The walls' runs: the middle of the fort pieces' platforms (their union thinned to lines, short spurs off, traced into lines that go
/// straight on at forks), cut where they enter no-go; runs mostly outside the perimeter or shorter than 20 units dropped.
fn wall_runs(input: &Input, g: &Grid, nogo: &Mask, region: &Mask) -> Vec<Vec<P>> {
    // A gate's towers ring its passage with platforms: it goes straight from end to end instead.
    let mut walk = g.mask();
    for w in &input.walls {
        if w.gate {
            // Past its ends a little, into the walkways either side.
            let (a, b) = (w.ends[0], w.ends[1]);
            let l = dist(a, b);
            if l > 1e-6 {
                let u = [(b[0] - a[0]) / l * GATE_OVERLAP, (b[1] - a[1]) / l * GATE_OVERLAP];
                g.fill_line(&mut walk, &[[a[0] - u[0], a[1] - u[1]], [b[0] + u[0], b[1] + u[1]]], 3.0);
            }

            continue;
        }

        for r in &w.platforms {
            g.fill_polygon(&mut walk, r);
        }

        g.fill_line(&mut walk, &w.walkway, 3.0);
    }

    let walk = g.close(&walk, 2.0);
    let mut skel = g.thin(&walk);
    remove_spurs(g, &mut skel, 30.0);
    let mut runs = vec![];
    for line in trace(g, &skel) {
        let samples: Vec<P> = line.iter().map(|&k| g.centre(k)).collect();
        let mut run: Vec<P> = vec![];
        let mut flush = |run: &mut Vec<P>| {
            let len: f64 = run.windows(2).map(|w| dist(w[0], w[1])).sum();
            let inside_share = run.iter().filter(|&&p| g.at(p).is_some_and(|k| region[k])).count() as f64 / run.len().max(1) as f64;
            if len >= 20.0 && inside_share >= 0.5 {
                runs.push(simplify(&smooth(run), 1.0));
            }

            run.clear();
        };

        for p in samples {
            if g.at(p).is_some_and(|k| nogo[k]) {
                flush(&mut run);
            } else {
                run.push(p);
            }
        }

        flush(&mut run);
    }

    runs
}

/// Branches from an end to a fork shorter than `max` taken off the lines.
pub(crate) fn remove_spurs(g: &Grid, skel: &mut Mask, max: f64) {
    for _ in 0..3 {
        let mut changed = false;
        let ends: Vec<usize> = (0..g.len()).filter(|&k| skel[k] && neighbours(g, skel, k) == 1).collect();
        for e in ends {
            if !skel[e] {
                continue;
            }

            let mut path = vec![e];
            let mut prev = usize::MAX;
            let mut k = e;
            let at_fork = loop {
                let next: Vec<usize> =
                    N8.iter().filter_map(|&d| g.step(k, d)).filter(|&c| skel[c] && c != prev && !path.contains(&c)).collect();
                if next.is_empty() {
                    break false;
                }

                if next.iter().any(|&c| crossings(g, skel, c) >= 3) || next.len() > 1 {
                    break true;
                }

                prev = k;
                k = next[0];
                path.push(k);
                if path.len() as f64 * g.cell > max {
                    break false;
                }
            };

            if at_fork && (path.len() as f64) * g.cell <= max {
                for c in path {
                    skel[c] = false;
                }

                changed = true;
            }
        }

        if !changed {
            break;
        }
    }
}

/// Lines one cell wide traced into polylines of cells: from each end (then around what is left, the loops), going on at a fork the way
/// that turns least; pieces under 6 cells dropped.
pub(crate) fn trace(g: &Grid, skel: &Mask) -> Vec<Vec<usize>> {
    let mut seen = vec![false; g.len()];
    let mut out = vec![];
    let ends: Vec<usize> = (0..g.len()).filter(|&k| skel[k] && neighbours(g, skel, k) == 1).collect();
    let rest: Vec<usize> = (0..g.len()).filter(|&k| skel[k]).collect();
    for s in ends.into_iter().chain(rest) {
        if seen[s] {
            continue;
        }

        let mut line = vec![s];
        seen[s] = true;
        let mut k = s;
        let mut dir = (0.0f64, 0.0f64);
        loop {
            let options: Vec<usize> = N8.iter().filter_map(|&d| g.step(k, d)).filter(|&c| skel[c] && !seen[c]).collect();
            let pick = options.into_iter().max_by(|&a, &b| {
                let score = |c: usize| {
                    let (di, dj) = ((c % g.w) as f64 - (k % g.w) as f64, (c / g.w) as f64 - (k / g.w) as f64);
                    let l = di.hypot(dj);
                    // Straight on first; then the nearer (4-neighbours).
                    (di * dir.0 + dj * dir.1) / l - 0.01 * l
                };
                score(a).total_cmp(&score(b))
            });
            let Some(c) = pick else { break };
            let (di, dj) = ((c % g.w) as f64 - (k % g.w) as f64, (c / g.w) as f64 - (k / g.w) as f64);
            let l = di.hypot(dj);
            dir = (0.7 * dir.0 + 0.3 * di / l, 0.7 * dir.1 + 0.3 * dj / l);
            seen[c] = true;
            line.push(c);
            k = c;
        }

        if line.len() >= 6 {
            out.push(line);
        }
    }

    out
}

/// The deployment zones as masks: where each alliance may deploy.
struct Zones {
    defender: Mask,
    attacker: Mask,
}

/// Both alliances' zones (docs/plans/siege_ai.md, "Decisions").
#[allow(clippy::too_many_arguments)]
fn deployment(out: &mut Layout, g: &Grid, region: &Mask, dout: &[f64], sea: &Mask, port: bool, bounds: (P, P), seed: usize) -> Zones {
    let (lo, hi) = bounds;
    let rect = vec![
        [lo[0] - OVERHANG, lo[1] - OVERHANG],
        [hi[0] + OVERHANG, lo[1] - OVERHANG],
        [hi[0] + OVERHANG, hi[1] + OVERHANG],
        [lo[0] - OVERHANG, hi[1] + OVERHANG],
    ];
    let within = |r: f64| -> Mask { dout.iter().map(|&d| d <= r).collect() };

    // The defender: the perimeter a little in (and the sea off the town, the harbour in it).
    let mut def = g.erode(region, DEFENDER_IN);
    if port {
        let near: Mask = (0..g.len()).map(|k| sea[k] && dout[k] <= DEFENDER_SEA).collect();
        let joined: Mask = (0..g.len()).map(|k| near[k] || def[k] || (sea[k] && dout[k] <= DEFENDER_IN + 2.0 * g.cell)).collect();
        let (label, _) = g.components(&joined);
        def = (0..g.len()).map(|k| def[k] || (near[k] && label[k] == label[seed])).collect();
    }

    let mut d = Deployment::default();
    d.polygons.push((ZoneKind::Additive, outer_loop(g, &def, 3.0)));
    d.polygons.push((ZoneKind::GuerrillaAdditive, outer_loop(g, &within(DEFENDER_GUERRILLA_OUT), 3.0)));
    out.defender = d;

    // The attacker: the whole map but the town and the ground around it; in a port, the land (short of the coast) and the sea away
    // from the defender's water and the shore, as separate polygons.
    let mut a = Deployment::default();
    let attacker: Mask = if port {
        let land: Mask = sea.iter().map(|&s| !s).collect();
        let (to_land, to_sea, to_def) = (g.distance(&land), g.distance(sea), g.distance(&def));
        let on_land: Mask = (0..g.len()).map(|k| !sea[k] && dout[k] > ATTACKER_OUT && to_sea[k] >= ATTACKER_SHORE).collect();
        let at_sea: Mask = (0..g.len()).map(|k| sea[k] && to_def[k] >= ATTACKER_OUT && to_land[k] >= ATTACKER_OFFSHORE).collect();
        let mut zone = g.mask();
        for part in [on_land, at_sea] {
            let (label, sizes) = g.components(&part);
            for (id, &size) in sizes.iter().enumerate() {
                if (size as f64) * g.cell * g.cell < 20_000.0 {
                    continue;
                }

                let piece: Mask = label.iter().map(|&l| l == id).collect();
                a.polygons.push((ZoneKind::Additive, outer_loop(g, &piece, 3.0)));
                // Its holes: the town, when the land goes all around it.
                let filled = g.fill_holes(&piece);
                let holes: Mask = (0..g.len()).map(|k| filled[k] && !piece[k]).collect();
                let (hl, hs) = g.components(&holes);
                for (h, &n) in hs.iter().enumerate() {
                    if (n as f64) * g.cell * g.cell >= 5_000.0 {
                        let hole: Mask = hl.iter().map(|&l| l == h).collect();
                        a.polygons.push((ZoneKind::Subtractive, outer_loop(g, &hole, 3.0)));
                    }
                }

                for (z, &p) in zone.iter_mut().zip(&piece) {
                    *z |= p;
                }
            }
        }

        zone
    } else {
        a.polygons.push((ZoneKind::Additive, rect.clone()));
        a.polygons.push((ZoneKind::Subtractive, outer_loop(g, &within(ATTACKER_OUT), 3.0)));
        dout.iter().map(|&d| d > ATTACKER_OUT).collect()
    };

    a.polygons.push((ZoneKind::GuerrillaAdditive, rect));
    a.polygons.push((ZoneKind::GuerrillaSubtractive, outer_loop(g, &within(ATTACKER_GUERRILLA_OUT), 3.0)));
    a.polygons.retain(|(_, p)| p.len() >= 3);
    out.attacker = a;
    Zones { defender: def, attacker }
}

/// Fort approach lines (`AIH_FORT_APPROACH`): in front of each outer gate; under `MIN_APPROACHES`, more in front of the wall stretches
/// farthest from those, else in front of the streets leaving the town (its entries), else around it. Each line's middle in the
/// attacker's zone `APPROACH_OUT` from the perimeter (a little further where that will not fit), across the way in, turned like CA's
/// (the town on their left); `MAX_APPROACHES` at most, spread round the town.
fn approaches(out: &mut Layout, input: &Input, ground: &Ground, town: &Settlement, attacker: &Mask, centre: P) {
    let g = &ground.g;
    let (lo, hi) = input.bounds;
    let good = |p: P| {
        p[0] >= lo[0] + 20.0
            && p[1] >= lo[1] + 20.0
            && p[0] <= hi[0] - 20.0
            && p[1] <= hi[1] - 20.0
            && g.at(p).is_some_and(|k| attacker[k] && !ground.nogo[k])
    };
    let dout_at = |p: P| g.at(p).map_or(f64::MAX, |k| town.dout[k]);

    // A line out from `from` along `dir` (turned a little, pushed a little further out where it will not fit).
    let place = |from: P, dir: P| -> Option<[P; 2]> {
        for extra in [0.0, 20.0, 40.0, 80.0] {
            for turn in [0.0f64, 0.17, -0.17, 0.35, -0.35, 0.52, -0.52] {
                let (sn, cs) = turn.sin_cos();
                let u = [dir[0] * cs - dir[1] * sn, dir[0] * sn + dir[1] * cs];
                let mut r = 0.0;
                let mut mid = None;
                while r < 4000.0 {
                    let p = [from[0] + u[0] * r, from[1] + u[1] * r];
                    let Some(k) = g.at(p) else { break };
                    if town.dout[k] >= APPROACH_OUT + extra {
                        mid = Some(p);
                        break;
                    }

                    r += 2.0;
                }

                let Some(m) = mid else { continue };
                let t = [-u[1], u[0]];
                for half in [60.0, 30.0] {
                    let (e0, e1) = ([m[0] - t[0] * half, m[1] - t[1] * half], [m[0] + t[0] * half, m[1] + t[1] * half]);
                    if good(m) && good(e0) && good(e1) {
                        let l = [e0, e1];
                        return Some(if crate::ports::winding(&l, centre) > 0.0 { l } else { [e1, e0] });
                    }
                }
            }
        }

        None
    };

    // The outward one of a line's two normals (towards the larger distance out of the perimeter); `None` when neither side is out.
    let outward = |p: P, n: P| -> Option<P> {
        let (a, b) = (dout_at([p[0] + n[0] * 40.0, p[1] + n[1] * 40.0]), dout_at([p[0] - n[0] * 40.0, p[1] - n[1] * 40.0]));
        if a.max(b) <= 0.0 || (a - b).abs() < 1e-9 {
            None
        } else if a > b {
            Some(n)
        } else {
            Some([-n[0], -n[1]])
        }
    };

    let bearing = |p: P| (p[1] - centre[1]).atan2(p[0] - centre[0]);
    let apart = |a: f64, b: f64| {
        let d = (a - b).rem_euclid(std::f64::consts::TAU);
        d.min(std::f64::consts::TAU - d)
    };

    // Ways in, each as (where from, outward): the outer gates, the walls (samples along them), the entries.
    let unit_normal = |a: P, b: P| {
        let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dz).max(1e-9);
        [-dz / l, dx / l]
    };
    let gates: Vec<(P, P)> = input
        .walls
        .iter()
        .enumerate()
        .filter(|&(i, w)| w.gate && !ground.inner.contains(&i))
        .filter_map(|(_, w)| {
            let mid = [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0];
            let dir = match city_side(g, town, w) {
                Some(s) => [-s[0], -s[1]],
                None => outward(mid, unit_normal(w.ends[0], w.ends[1]))?,
            };
            Some((mid, dir))
        })
        .collect();
    let walls: Vec<(P, P)> = out
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Wall)
        .flat_map(|e| {
            let line = resample(&e.line, 20.0);
            (1..line.len()).map(move |i| (line[i], unit_normal(line[i - 1], line[i])))
        })
        .filter_map(|(p, n)| {
            // An outer wall: the outside within reach of it.
            let o = outward(p, n)?;
            (dout_at([p[0] + o[0] * 40.0, p[1] + o[1] * 40.0]) > 0.0).then_some((p, o))
        })
        .collect();
    let entries: Vec<(P, P)> = out
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Entry)
        .map(|n| {
            let d = [n.centre[0] - centre[0], n.centre[1] - centre[1]];
            let l = d[0].hypot(d[1]).max(1e-9);
            (n.centre, [d[0] / l, d[1] / l])
        })
        .collect();
    let ring: Vec<(P, P)> = (0..8)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::FRAC_PI_4;
            (centre, [a.cos(), a.sin()])
        })
        .collect();

    // Placed from each set in turn, the one farthest round from those placed first, while some are far enough round (the gates: any
    // not on the same line as one placed).
    let mut placed: Vec<[P; 2]> = vec![];
    for (set, least, upto) in [
        (&gates, 0.25, MAX_APPROACHES),
        (&walls, APPROACH_APART, MIN_APPROACHES),
        (&entries, APPROACH_APART, if walls.is_empty() { MAX_APPROACHES } else { MIN_APPROACHES }),
        (&ring, APPROACH_APART, MIN_APPROACHES),
    ] {
        let mut left: Vec<(P, P)> = set.clone();
        while placed.len() < upto && !left.is_empty() {
            let mids: Vec<f64> = placed.iter().map(|l| bearing([(l[0][0] + l[1][0]) / 2.0, (l[0][1] + l[1][1]) / 2.0])).collect();
            let spread = |p: P| mids.iter().map(|&m| apart(bearing(p), m)).fold(std::f64::consts::PI, f64::min);
            let Some(i) = (0..left.len()).max_by(|&a, &b| spread(left[a].0).total_cmp(&spread(left[b].0))) else { break };
            let (from, dir) = left.swap_remove(i);
            if spread(from) < least {
                break;
            }

            if let Some(l) = place(from, dir) {
                let m = [(l[0][0] + l[1][0]) / 2.0, (l[0][1] + l[1][1]) / 2.0];
                let s = mids.iter().map(|&b| apart(bearing(m), b)).fold(std::f64::consts::PI, f64::min);
                if s >= least.min(0.25) {
                    placed.push(l);
                }
            }
        }
    }

    out.approaches = placed;
    if out.approaches.len() < MIN_APPROACHES {
        out.warnings.push(format!("only {} approach lines fit on the map around the settlement", out.approaches.len()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_of_zero_keeps_the_line_and_does_not_ask_for_endless_points() {
        let line = [[0.0, 0.0], [10.0, 0.0]];
        assert_eq!(resample(&line, 0.0), line.to_vec());
        assert_eq!(resample(&line, f64::NAN), line.to_vec());
        assert_eq!(resample(&line, 5.0).len(), 3);
    }
    use crate::Capture;

    /// A straight wall from p to q: pieces of 20, the walkway on the axis, 6 thick; the `gate_at`th piece a gate.
    fn side(p: P, q: P, gate_at: Option<usize>, walls: &mut Vec<WallPiece>) {
        let n = (dist(p, q) / 20.0).round() as usize;
        for i in 0..n {
            let s = [p[0] + (q[0] - p[0]) * i as f64 / n as f64, p[1] + (q[1] - p[1]) * i as f64 / n as f64];
            let e = [p[0] + (q[0] - p[0]) * (i + 1) as f64 / n as f64, p[1] + (q[1] - p[1]) * (i + 1) as f64 / n as f64];
            let d = [(e[0] - s[0]) / 20.0, (e[1] - s[1]) / 20.0];
            let nrm = [-d[1] * 3.0, d[0] * 3.0];
            let fp = vec![
                [s[0] - nrm[0], s[1] - nrm[1]],
                [e[0] - nrm[0], e[1] - nrm[1]],
                [e[0] + nrm[0], e[1] + nrm[1]],
                [s[0] + nrm[0], s[1] + nrm[1]],
            ];
            walls.push(WallPiece {
                footprint: vec![fp.clone()],
                platforms: vec![fp],
                walkway: vec![],
                gate: gate_at == Some(i),
                ends: [s, e],
                ..WallPiece::default()
            });
        }
    }

    /// A walled square town with a gate on the south side and a block of houses in the middle.
    fn town() -> Input {
        let mut walls = vec![];
        let (a, b) = (300.0, 700.0);
        side([a, a], [b, a], Some(10), &mut walls);
        side([b, a], [b, b], None, &mut walls);
        side([b, b], [a, b], None, &mut walls);
        side([a, b], [a, a], None, &mut walls);
        let block = |x0: f64, z0: f64, x1: f64, z1: f64| vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]];
        // A ring road 30 wide inside the walls, two streets 30 wide crossing in the middle.
        Input {
            bounds: ([0.0, 0.0], [1000.0, 1000.0]),
            nogo: vec![],
            obstacles: vec![
                block(333.0, 333.0, 485.0, 485.0),
                block(515.0, 333.0, 667.0, 485.0),
                block(333.0, 515.0, 485.0, 667.0),
                block(515.0, 515.0, 667.0, 667.0),
            ],
            walls,
            captures: vec![Capture { at: [500.0, 500.0], major: true, tower: false }],
            ..Input::default()
        }
    }

    #[test]
    fn walled_town() {
        let l = generate(&town());
        eprintln!("{}\n{:?}", l.summary(), l.warnings);
        assert!(l.perimeter.len() >= 4);
        let r = crate::check::check(&l);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert!(l.nodes.iter().any(|n| n.kind == NodeKind::Area));
        assert!(l.edges.iter().any(|e| e.kind == EdgeKind::Street));
        assert_eq!(l.edges.iter().filter(|e| e.kind == EdgeKind::Wall).count(), 1);

        // Its battlefield zones: strips along the wall run (one per side of the square), every walkway segment's middle in one of them.
        assert!(l.wall_zones.len() >= 4, "{} zones", l.wall_zones.len());
        let wall = &l.edges.iter().find(|e| e.kind == EdgeKind::Wall).expect("a wall").line;
        for w in wall.windows(2).filter(|w| dist(w[0], w[1]) > 1.0) {
            let mid = [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0];
            assert!(l.wall_zones.iter().any(|z| inside(mid, z)), "the walkway at {mid:?} in no zone");
        }
        // No two share ground (a building in two zones crashes the battle).
        for (j, b) in l.wall_zones.iter().enumerate() {
            for a in &l.wall_zones[..j] {
                assert!(!crate::raster::polygons_overlap(a, b), "zones overlap: {a:?} {b:?}");
            }
        }
        assert!(l.approaches.len() >= MIN_APPROACHES);
    }

    /// The town without its capture point (a decompiled tile) and a small closed yard at the middle of its walls, where it was looked for.
    #[test]
    fn a_town_without_captures_is_found_by_its_gates() {
        let with = perimeter(&town());
        let mut t = town();
        t.captures.clear();
        let bar = |x0: f64, z0: f64, x1: f64, z1: f64| vec![[x0, z0], [x1, z0], [x1, z1], [x0, z1]];
        t.nogo = vec![
            bar(486.0, 486.0, 514.0, 489.0),
            bar(486.0, 511.0, 514.0, 514.0),
            bar(486.0, 486.0, 489.0, 514.0),
            bar(511.0, 486.0, 514.0, 514.0),
        ];
        let l = generate(&t);
        let (a, b) = (area2(&with).abs(), area2(&l.perimeter).abs());
        assert!((a - b).abs() < a * 0.02, "the perimeter's area {b}, with the capture {a}");
        assert!(l.nodes.iter().any(|n| n.kind == NodeKind::Area));
        assert!(l.warnings.iter().any(|w| w.contains("no capture points")), "{:?}", l.warnings);
        let r = crate::check::check(&l);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
    }

    /// Without walls either: the blocks standing together, not the farms around them or the map's middle.
    #[test]
    fn a_village_without_captures_is_found_by_its_blocks() {
        let block = |x: f64, z: f64, s: f64| vec![[x, z], [x + s, z], [x + s, z + s], [x, z + s]];
        let mut t = Input { bounds: ([0.0, 0.0], [2000.0, 2000.0]), ..Input::default() };
        for i in 0..4 {
            for j in 0..4 {
                t.nogo.push(block(300.0 + 100.0 * f64::from(i), 300.0 + 100.0 * f64::from(j), 70.0));
            }
        }
        t.obstacles = vec![block(1000.0, 1000.0, 15.0), block(1500.0, 700.0, 15.0), block(900.0, 1700.0, 15.0)];
        let p = perimeter(&t);
        assert!(p.len() >= 4);
        assert!(p.iter().all(|q| (240.0..=730.0).contains(&q[0]) && (240.0..=730.0).contains(&q[1])), "{p:?}");
        assert!(inside([500.0, 485.0], &p));
    }

    /// A ring of cliffs (an outline and the one it holds as a hole) is the ring only.
    #[test]
    fn steep_outlines_are_filled_even_odd() {
        let square = |a: f64, b: f64| vec![[a, a], [b, a], [b, b], [a, b]];
        let g = Grid::new([0.0, 0.0], [100.0, 100.0], 2.0);
        let m = even_odd(&g, &[square(10.0, 90.0), square(30.0, 70.0)]);
        let at = |x: f64, z: f64| m[g.at([x, z]).expect("on the grid")];
        assert!(at(20.0, 50.0) && at(80.0, 80.0));
        assert!(!at(50.0, 50.0) && !at(5.0, 5.0));
    }

    /// A steep bank across the east side of the town's ring road: the streets keep off it (made without it, one runs over it, and the
    /// check finds it).
    #[test]
    fn steep_ground_blocks_the_streets() {
        let bank = vec![[662.0, 430.0], [698.0, 430.0], [698.0, 570.0], [662.0, 570.0]];
        let on_bank = |p: P| (664.0..=696.0).contains(&p[0]) && (432.0..=568.0).contains(&p[1]);
        let input = Input { steep: vec![bank], ..town() };
        let l = generate(&input);
        eprintln!("{}\n{:?}", l.summary(), l.warnings);
        assert!(!l.edges.is_empty() && !l.nodes.is_empty());
        for e in l.edges.iter().filter(|e| e.kind != EdgeKind::Wall) {
            assert!(!e.line.iter().any(|&p| on_bank(p)), "a {:?} edge on the bank: {:?}", e.kind, e.line);
        }

        assert!(!l.nodes.iter().any(|n| on_bank(n.centre)), "a node on the bank");
        assert!(crate::check::check_steep(&l, &input.steep).is_empty());

        let blind = generate(&Input { steep: vec![], ..input.clone() });
        assert!(
            !crate::check::check_steep(&blind, &input.steep).is_empty(),
            "made without the bank, no street crosses it: {}",
            blind.summary()
        );
    }

    /// A citadel inside an open town: a walled square with its own gate on the north side, the main capture in it. The street graph is
    /// one, through the citadel's gate.
    #[test]
    fn inner_gates_are_ways_through() {
        let mut input = Input { obstacles: vec![], ..town() };
        let (a, b) = (420.0, 580.0);
        let mut inner = vec![];
        side([a, a], [b, a], None, &mut inner);
        side([b, a], [b, b], None, &mut inner);
        side([b, b], [a, b], Some(4), &mut inner);
        side([a, b], [a, a], None, &mut inner);
        let gate = inner
            .iter()
            .find(|w| w.gate)
            .map(|w| [(w.ends[0][0] + w.ends[1][0]) / 2.0, (w.ends[0][1] + w.ends[1][1]) / 2.0])
            .expect("a gate");
        input.walls.extend(inner);
        let l = generate(&input);
        eprintln!("{}\n{:?}", l.summary(), l.warnings);
        let r = crate::check::check(&l);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert!(!r.notes.iter().any(|n| n.contains("parts")), "{:?}", r.notes);
        let near = |a: P, b: P| {
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let t = (((gate[0] - a[0]) * dx + (gate[1] - a[1]) * dz) / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
            dist([a[0] + t * dx, a[1] + t * dz], gate) < 8.0
        };
        let through = l.edges.iter().filter(|e| e.kind == EdgeKind::Street).any(|e| e.line.windows(2).any(|w| near(w[0], w[1])));
        assert!(through, "no street through the citadel's gate at {gate:?}");
    }

    /// A camp: a square palisade of side 200 (pieces every 10 along their z, 10 long towards -z, the camp on their +x), an opening of
    /// 30 in the middle of each side.
    fn camp() -> Input {
        let mut input = Input {
            bounds: ([0.0, 0.0], [1000.0, 1000.0]),
            captures: vec![Capture { at: [500.0, 500.0], major: true, tower: false }],
            ..Input::default()
        };
        for side in 0..4 {
            let (c, s) = (std::f64::consts::FRAC_PI_2 * f64::from(side)).sin_cos();
            let (along, inward) = ([-c, s], [-s, -c]);
            for k in -9..=9 {
                if (-1..=1).contains(&k) {
                    continue;
                }

                let t = f64::from(k) * 10.0;
                let at = [500.0 + s * 100.0 + along[0] * t, 500.0 + c * 100.0 + along[1] * t];
                let p = |a: f64, z: f64| [at[0] + inward[0] * a + along[0] * z, at[1] + inward[1] * a + along[1] * z];
                input.walls.push(WallPiece {
                    footprint: vec![vec![p(-0.5, 0.25), p(0.5, 0.25), p(0.5, -10.25), p(-0.5, -10.25)]],
                    ends: [at, at],
                    ..WallPiece::default()
                });
                input.palisade.push(crate::PalisadePiece { at });
            }
        }

        input
    }

    #[test]
    fn camp_has_an_entry_at_each_opening() {
        let l = generate(&camp());
        eprintln!(
            "{}
{:?}",
            l.summary(),
            l.warnings
        );
        assert_eq!(l.nodes.iter().filter(|n| n.kind == NodeKind::Entry).count(), 4);
        assert_eq!(l.edges.iter().filter(|e| e.kind == EdgeKind::Palisade).count(), 4);
        // Outside the palisade.
        for n in l.nodes.iter().filter(|n| n.kind == NodeKind::Entry) {
            assert!((n.centre[0] - 500.0).abs().max((n.centre[1] - 500.0).abs()) > 100.0, "{:?}", n.centre);
        }
    }

    /// An axis-aligned square of side 2 h around c, as a polygon in order.
    fn square_at(c: P, h: f64) -> Vec<P> {
        vec![[c[0] - h, c[1] - h], [c[0] + h, c[1] - h], [c[0] + h, c[1] + h], [c[0] - h, c[1] + h]]
    }

    /// A node of the given kind whose rectangle is the square of side 2 h around c, with `boundary` as its Boundary.
    fn square_node(kind: NodeKind, c: P, h: f64, boundary: Vec<P>) -> Node {
        let s = square_at(c, h);
        Node { kind, centre: c, bbox: [s[0], s[1], s[2], s[3]], boundary }
    }

    /// The x and z ranges of a set of points.
    fn extent(pts: &[P]) -> (P, P) {
        pts.iter()
            .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
    }

    /// A rectangle that overlaps a smaller one: the larger is shrunk until they no longer overlap, the smaller is left as it was, and
    /// rectangles apart (and none at all) are left alone.
    #[test]
    fn separate_shrinks_the_larger_of_two_overlapping_rectangles() {
        let mut rects =
            [Rect { c: [0.0, 0.0], u: [1.0, 0.0], hx: 10.0, hz: 10.0 }, Rect { c: [12.0, 0.0], u: [1.0, 0.0], hx: 4.0, hz: 4.0 }];
        assert!(overlap(&rects[0], &rects[1]));
        separate(&mut rects);
        assert!(!overlap(&rects[0], &rects[1]));
        assert!(rects[0].hx < 10.0 && rects[0].hz < 10.0);
        assert_eq!((rects[1].hx, rects[1].hz), (4.0, 4.0));

        let apart = [Rect { c: [0.0, 0.0], u: [1.0, 0.0], hx: 5.0, hz: 5.0 }, Rect { c: [50.0, 0.0], u: [0.0, 1.0], hx: 5.0, hz: 5.0 }];
        let mut moved = apart;
        separate(&mut moved);
        for (a, b) in apart.iter().zip(&moved) {
            assert_eq!((a.c, a.u, a.hx, a.hz), (b.c, b.u, b.hx, b.hz));
        }

        separate(&mut []);
    }

    /// A square node on open ground: its Boundary is a closed outline holding its rectangle, within its reach (grown 3 and a cell) of
    /// its centre and about as far out on each side. A rectangle that is a point gives none.
    #[test]
    fn node_boundary_on_open_ground_is_a_disc_around_the_node() {
        let input = Input { bounds: ([0.0, 0.0], [400.0, 400.0]), ..Input::default() };
        let c = [200.0, 200.0];
        let node = square_node(NodeKind::Area, c, 10.0, vec![]);
        let b = node_boundary(&input, &node, &[], Some(30.0));
        assert!(b.len() >= 3, "{b:?}");
        assert!(inside(c, &b));
        for &p in &node.bbox {
            assert!(inside(p, &b), "the corner {p:?} outside the Boundary");
        }

        for &p in &b {
            assert!(dist(p, c) <= 30.0 + 3.0 + 2.0 * CELL, "{p:?} out of reach");
        }

        let (lo, hi) = extent(&b);
        assert!(((c[0] - lo[0]) - (hi[0] - c[0])).abs() <= CELL && ((c[1] - lo[1]) - (hi[1] - c[1])).abs() <= CELL, "{lo:?} {hi:?}");
        assert!(hi[0] - c[0] >= 30.0, "{hi:?}");

        // The generator's own reach gives one too.
        assert!(node_boundary(&input, &node, &[], None).len() >= 3);

        let point = Node { bbox: [c; 4], ..node };
        assert!(node_boundary(&input, &point, &[], Some(30.0)).is_empty());
    }

    /// A building east of the node and a neighbour with a Boundary of its own west of it: the Boundary stops at the building's face
    /// (grown 3 onto it) and at the neighbour's Boundary.
    #[test]
    fn node_boundary_stops_at_buildings_and_other_boundaries() {
        let c = [200.0, 200.0];
        let input = Input {
            bounds: ([0.0, 0.0], [400.0, 400.0]),
            obstacles: vec![vec![[220.0, 150.0], [300.0, 150.0], [300.0, 250.0], [220.0, 250.0]]],
            ..Input::default()
        };
        let node = square_node(NodeKind::Area, c, 8.0, vec![]);
        let neighbour =
            square_node(NodeKind::Area, [150.0, 200.0], 10.0, vec![[120.0, 150.0], [180.0, 150.0], [180.0, 250.0], [120.0, 250.0]]);
        let b = node_boundary(&input, &node, std::slice::from_ref(&neighbour), Some(40.0));
        assert!(b.len() >= 3 && inside(c, &b), "{b:?}");
        let (lo, hi) = extent(&b);
        assert!(hi[0] <= 220.0 + 3.0 + 2.0 * CELL, "into the building: {hi:?}");
        assert!(lo[0] >= 180.0 - 2.0 * CELL, "into the neighbour's Boundary: {lo:?}");
    }

    /// A corridor 40 wide (z 30..70) between two buildings over x 30..170, open ground at both ends; the sides `street_sides` gives a
    /// straight line from a node at x 10 to one at x 190 along its middle, the nodes with their Boundaries (their rectangles) or without.
    fn corridor_sides(with_boundaries: bool) -> [Vec<P>; 2] {
        let input = Input {
            bounds: ([0.0, 0.0], [200.0, 100.0]),
            obstacles: vec![
                vec![[30.0, 70.0], [170.0, 70.0], [170.0, 150.0], [30.0, 150.0]],
                vec![[30.0, -50.0], [170.0, -50.0], [170.0, 30.0], [30.0, 30.0]],
            ],
            ..Input::default()
        };
        let node = |c: P| square_node(NodeKind::Area, c, 10.0, if with_boundaries { square_at(c, 10.0) } else { vec![] });
        let (a, b) = (node([10.0, 50.0]), node([190.0, 50.0]));
        street_sides(&input, &[[10.0, 50.0], [190.0, 50.0]], &a, &b, &[]).expect("a corridor")
    }

    /// Down the corridor: one side on each side of the line (the first on its left, +z), each at the corridor's face, as far out as
    /// each other; with the nodes' Boundaries or without.
    #[test]
    fn street_sides_follow_the_corridor_faces() {
        for with_boundaries in [false, true] {
            let sides = corridor_sides(with_boundaries);
            // Each side where it crosses x = 50, 100 and 150 (it is simplified: its points may all be past the middle).
            let z_at = |s: &[P], x: f64| {
                s.windows(2)
                    .find(|w| (w[0][0] - x) * (w[1][0] - x) <= 0.0 && w[0][0] != w[1][0])
                    .map(|w| w[0][1] + (x - w[0][0]) / (w[1][0] - w[0][0]) * (w[1][1] - w[0][1]))
            };
            for x in [50.0, 100.0, 150.0] {
                let left = z_at(&sides[0], x).unwrap_or_else(|| panic!("{with_boundaries}: no left side at {x}: {sides:?}"));
                let right = z_at(&sides[1], x).unwrap_or_else(|| panic!("{with_boundaries}: no right side at {x}: {sides:?}"));
                assert!(left > 66.0 && left <= 70.0 + CELL, "{with_boundaries}: {left} at {x}");
                assert!((30.0 - CELL..34.0).contains(&right), "{with_boundaries}: {right} at {x}");
                assert!(((left - 50.0) - (50.0 - right)).abs() <= CELL, "{with_boundaries}: {left} {right} at {x}");
            }
        }
    }

    /// The sides are at the faces, so nowhere through a building (two cells in from its faces). They are: where the corridor opens
    /// onto open ground by a node, a side goes out 80 there and straight back to the face, across the building's corner.
    #[test]
    fn street_sides_do_not_cross_the_buildings() {
        let deep = |p: P| {
            (30.0 + 2.0 * CELL..=170.0 - 2.0 * CELL).contains(&p[0])
                && ((70.0 + 2.0 * CELL..=150.0 - 2.0 * CELL).contains(&p[1]) || (-50.0 + 2.0 * CELL..=30.0 - 2.0 * CELL).contains(&p[1]))
        };
        for with_boundaries in [false, true] {
            for s in &corridor_sides(with_boundaries) {
                for w in s.windows(2) {
                    let n = (dist(w[0], w[1]) / 0.5).ceil().max(1.0) as usize;
                    for i in 0..=n {
                        let t = i as f64 / n as f64;
                        let p = [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t];
                        assert!(!deep(p), "{with_boundaries}: a side through a building at {p:?}: {s:?}");
                    }
                }
            }
        }
    }

    /// No line, or a line that never leaves the nodes, has no corridor.
    #[test]
    fn street_sides_without_a_corridor_are_none() {
        let input = Input { bounds: ([0.0, 0.0], [200.0, 100.0]), ..Input::default() };
        let (a, b) = (square_node(NodeKind::Area, [10.0, 50.0], 10.0, vec![]), square_node(NodeKind::Area, [25.0, 50.0], 10.0, vec![]));
        assert!(street_sides(&input, &[], &a, &b, &[]).is_none());
        assert!(street_sides(&input, &[[10.0, 50.0]], &a, &b, &[]).is_none());
        assert!(street_sides(&input, &[[10.0, 50.0], [25.0, 50.0]], &a, &b, &[]).is_none());
    }

    /// The walls' runs of a straight wall, an L of two, a gate in the middle and no-go across it; none without walls or outside the
    /// perimeter.
    #[test]
    fn wall_runs_follow_the_walkways() {
        let g = Grid::new([0.0, 0.0], [300.0, 300.0], CELL);
        let all: Mask = vec![true; g.len()];
        let nogo = g.mask();
        let length = |r: &[P]| r.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();

        let mut walls = vec![];
        side([50.0, 100.0], [250.0, 100.0], None, &mut walls);
        let straight = Input { walls, ..Input::default() };
        let runs = wall_runs(&straight, &g, &nogo, &all);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!(runs[0].iter().all(|p| (p[1] - 100.0).abs() <= 3.0), "{runs:?}");
        assert!(length(&runs[0]) >= 180.0, "{}", length(&runs[0]));

        // Outside the perimeter: none.
        assert!(wall_runs(&straight, &g, &nogo, &g.mask()).is_empty());
        // No walls: none.
        assert!(wall_runs(&Input::default(), &g, &nogo, &all).is_empty());

        // No-go across its middle cuts it in two, neither in the no-go.
        let mut cut = g.mask();
        g.fill_polygon(&mut cut, &[[140.0, 80.0], [160.0, 80.0], [160.0, 120.0], [140.0, 120.0]]);
        let runs = wall_runs(&straight, &g, &cut, &all);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!(runs.iter().flatten().all(|p| !(141.0..=159.0).contains(&p[0])), "{runs:?}");

        // A gate in the middle: still one run, straight through it.
        let mut walls = vec![];
        side([50.0, 100.0], [250.0, 100.0], Some(5), &mut walls);
        let runs = wall_runs(&Input { walls, ..Input::default() }, &g, &nogo, &all);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!(runs[0].iter().all(|p| (p[1] - 100.0).abs() <= 3.0), "{runs:?}");

        // An L: one run round its corner.
        let mut walls = vec![];
        side([50.0, 100.0], [250.0, 100.0], None, &mut walls);
        side([250.0, 100.0], [250.0, 280.0], None, &mut walls);
        let runs = wall_runs(&Input { walls, ..Input::default() }, &g, &nogo, &all);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!(runs[0].iter().any(|&p| dist(p, [250.0, 100.0]) <= 8.0), "no corner: {runs:?}");
        assert!(length(&runs[0]) >= 340.0, "{}", length(&runs[0]));
    }

    /// A square town of side 200 in the middle of a map of 2000, its distance field and no sea.
    fn square_town() -> (Grid, Mask, Vec<f64>, usize) {
        let g = Grid::new([0.0, 0.0], [2000.0, 2000.0], 4.0);
        let mut region = g.mask();
        g.fill_polygon(&mut region, &square_at([1000.0, 1000.0], 100.0));
        let dout = g.distance(&region);
        let seed = g.at([1000.0, 1000.0]).expect("on the grid");
        (g, region, dout, seed)
    }

    /// An inland square town's zones: the defender's inside the perimeter and about the town's middle, the attacker's past
    /// `ATTACKER_OUT` and the map's rectangle with its overhang; the two apart, every polygon closed.
    #[test]
    fn deployment_of_an_inland_square_town() {
        let (g, region, dout, seed) = square_town();
        let bounds = ([0.0, 0.0], [2000.0, 2000.0]);
        let mut out = Layout::default();
        let zones = deployment(&mut out, &g, &region, &dout, &g.mask(), false, bounds, seed);

        let kinds = |d: &Deployment| d.polygons.iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(kinds(&out.defender), [ZoneKind::Additive, ZoneKind::GuerrillaAdditive]);
        assert_eq!(
            kinds(&out.attacker),
            [ZoneKind::Additive, ZoneKind::Subtractive, ZoneKind::GuerrillaAdditive, ZoneKind::GuerrillaSubtractive]
        );
        for (_, p) in out.defender.polygons.iter().chain(&out.attacker.polygons) {
            assert!(p.len() >= 3, "{p:?}");
        }

        assert_eq!(extent(&out.attacker.polygons[0].1), ([-OVERHANG, -OVERHANG], [2000.0 + OVERHANG, 2000.0 + OVERHANG]));

        // The defender's: inside the town, a little in, as far in on each side.
        let (lo, hi) = extent(&out.defender.polygons[0].1);
        assert!(lo[0] >= 900.0 && lo[1] >= 900.0 && hi[0] <= 1100.0 && hi[1] <= 1100.0, "{lo:?} {hi:?}");
        assert!(((lo[0] - 900.0) - (1100.0 - hi[0])).abs() <= g.cell && ((lo[1] - 900.0) - (1100.0 - hi[1])).abs() <= g.cell);

        assert!(zones.defender.iter().any(|&d| d));
        for k in 0..g.len() {
            assert!(!zones.defender[k] || region[k], "the defender's zone outside the town");
            assert!(!zones.attacker[k] || dout[k] > ATTACKER_OUT, "the attacker's zone near the town");
            assert!(!(zones.defender[k] && zones.attacker[k]));
        }
    }

    /// No town at all: no panic, and the attacker's polygons are still all closed ones.
    #[test]
    fn deployment_without_a_town_does_not_panic() {
        let g = Grid::new([0.0, 0.0], [400.0, 400.0], 4.0);
        let region = g.mask();
        let dout = g.distance(&region);
        let mut out = Layout::default();
        let zones = deployment(&mut out, &g, &region, &dout, &g.mask(), false, ([0.0, 0.0], [400.0, 400.0]), 0);
        assert!(!zones.defender.iter().any(|&d| d));
        assert!(out.attacker.polygons.iter().all(|(_, p)| p.len() >= 3));
    }

    /// The walled town's approach lines: one in front of its gate (south), the walls the rest (three in all), every one's middle in
    /// the attacker's zone as far out of the town as the others', the town on their left.
    #[test]
    fn approaches_face_the_gate_first() {
        let input = town();
        let l = generate(&input);
        assert_eq!(l.approaches.len(), MIN_APPROACHES, "{:?}", l.approaches);
        let mid = |a: &[P; 2]| [(a[0][0] + a[1][0]) / 2.0, (a[0][1] + a[1][1]) / 2.0];
        let gate = mid(&l.approaches[0]);
        assert!((gate[0] - 510.0).abs() <= 20.0 && gate[1] < 300.0 - ATTACKER_OUT, "the first not in front of the gate: {gate:?}");
        // The town is a square: the distance out of it is the larger of the two axes' out of 300..700.
        let out = |p: P| (300.0 - p[0]).max(p[0] - 700.0).max(300.0 - p[1]).max(p[1] - 700.0);
        let d0 = out(gate);
        for a in &l.approaches {
            let m = mid(a);
            assert!((out(m) - d0).abs() <= 30.0, "{m:?} at {} out, the gate's at {d0}", out(m));
            assert!(out(m) > ATTACKER_OUT, "{m:?} not in the attacker's zone");
            assert!(crate::ports::winding(a, [500.0, 500.0]) > 0.0, "{a:?}");
        }
    }

    /// No room around the town for the attacker: no approach lines, and a warning.
    #[test]
    fn approaches_without_room_warn() {
        let mut input = town();
        input.bounds = ([250.0, 250.0], [750.0, 750.0]);
        let l = generate(&input);
        assert!(l.approaches.is_empty(), "{:?}", l.approaches);
        assert!(l.warnings.iter().any(|w| w.contains("approach lines")), "{:?}", l.warnings);
    }

    /// Captures inside the perimeter lie in a node's rectangle: the main one in the crossing, a minor one on the ring road.
    #[test]
    fn captures_lie_in_boxes() {
        let mut input = town();
        input.captures.push(Capture { at: [318.0, 420.0], major: false, tower: false });
        let l = generate(&input);
        let problems = crate::check::check_captures(&l, &input);
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// A 15 m wall's way up on the city side gets an area at its foot (its rectangle holds the ground there); an 8 m wall's does not.
    #[test]
    fn tall_walls_ladders_get_an_area() {
        let foot = [600.0, 306.0];
        let areas = |l: &Layout| l.nodes.iter().filter(|n| n.kind == NodeKind::Area).count();
        let base = areas(&generate(&town()));
        for (height, expect) in [(15.0, base + 1), (8.0, base)] {
            let mut input = town();
            for w in &mut input.walls {
                w.height = height;
                if crate::raster::seg_dist(foot, w.ends[0], w.ends[1]) < 10.0 {
                    w.access.push(foot);
                }
            }

            let l = generate(&input);
            assert_eq!(areas(&l), expect, "walls {height} high");
            if height >= WallPiece::TALL {
                assert!(l.nodes.iter().any(|n| n.kind == NodeKind::Area && inside([600.0, 309.0], &n.bbox)), "no area at the foot");
            }
        }
    }

    /// The rectangles grow as big as their ground: the main capture's fills the crossing of the two 30 wide streets (about 30 across),
    /// and no two overlap.
    #[test]
    fn boxes_are_as_big_as_their_ground() {
        let l = generate(&town());
        let r = l.nodes.iter().find(|n| inside([500.0, 500.0], &n.bbox)).expect("a node at the crossing");
        let (lo, hi) = extent(&r.bbox);
        assert!(hi[0] - lo[0] >= 26.0 && hi[1] - lo[1] >= 26.0, "{lo:?} {hi:?}");
        for (i, a) in l.nodes.iter().enumerate() {
            for b in &l.nodes[i + 1..] {
                assert!(!a.bbox.iter().any(|&p| inside_strict(p, &b.bbox)), "{:?} in {:?}", a.bbox, b.bbox);
            }
        }
    }

    fn inside_strict(p: P, q: &[P; 4]) -> bool {
        let (lo, hi) = extent(q);
        p[0] > lo[0] + 0.5 && p[0] < hi[0] - 0.5 && p[1] > lo[1] + 0.5 && p[1] < hi[1] - 0.5
    }

    /// A plaza's Boundary that runs down a street is cut across the street's mouth.
    #[test]
    fn a_boundary_is_capped_at_the_street_mouth() {
        // The plaza 0..40, the street 15..25 going north from it, blocked ground all around.
        let poly = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [25.0, 40.0], [25.0, 80.0], [15.0, 80.0], [15.0, 40.0], [0.0, 40.0]];
        let free = |p: P| ((0.0..=40.0).contains(&p[0]) && (0.0..=40.0).contains(&p[1])) || ((15.0..=25.0).contains(&p[0]) && p[1] >= 40.0);
        // On a face: within 2.5 of the blocked ground (the street goes on past 80: its far end is open).
        let near = |p: P| {
            let faces: [(P, P); 7] = [
                ([0.0, 0.0], [40.0, 0.0]),
                ([40.0, 0.0], [40.0, 40.0]),
                ([40.0, 40.0], [25.0, 40.0]),
                ([25.0, 40.0], [25.0, 200.0]),
                ([15.0, 200.0], [15.0, 40.0]),
                ([15.0, 40.0], [0.0, 40.0]),
                ([0.0, 40.0], [0.0, 0.0]),
            ];
            faces.iter().any(|&(a, b)| crate::raster::seg_dist(p, a, b) <= FACE_TOUCH)
        };
        let bbox = [[5.0, 5.0], [35.0, 5.0], [35.0, 35.0], [5.0, 35.0]];
        let capped = cap_at_mouths(&poly, &bbox, &near, &free);
        let top = capped.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        assert!((top - 40.0).abs() < 1e-9, "{capped:?}");
        assert_eq!(capped.len(), 6, "{capped:?}");

        // A chord that would cut the rectangle is not taken.
        let tall = [[5.0, 5.0], [35.0, 5.0], [35.0, 35.0], [5.0, 35.0]].map(|p| [p[0], p[1] * 1.6]);
        let kept = cap_at_mouths(&poly, &tall, &near, &free);
        assert!(kept.iter().any(|p| p[1] > 40.0), "{kept:?}");
    }
    /// No two Boundaries overlap, and no edge (its line, a street's sides) runs through a node it does not join.
    #[test]
    fn boundaries_and_edges_keep_to_their_own_ground() {
        let mut input = town();
        input.captures.push(Capture { at: [318.0, 420.0], major: false, tower: false });
        let l = generate(&input);
        let r = crate::check::check(&l);
        let bad: Vec<&String> = r.notes.iter().filter(|n| n.contains("overlap") || n.contains("runs through")).collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(r.problems.is_empty(), "{:?}", r.problems);
    }
    /// A Boundary next to a no-go region turned 20 degrees is laid on its outline (not on the raster's steps beside it), as next to a
    /// wall's.
    #[test]
    fn a_boundary_follows_the_no_go_regions_and_walls() {
        let (s, c) = (20f64.to_radians().sin(), 20f64.to_radians().cos());
        let turn = |x: f64, z: f64| [500.0 + x * c - z * s, 500.0 + x * s + z * c];
        let region = vec![turn(12.0, -40.0), turn(60.0, -40.0), turn(60.0, 40.0), turn(12.0, 40.0)];
        let wall = vec![turn(-60.0, -40.0), turn(-14.0, -40.0), turn(-14.0, 40.0), turn(-60.0, 40.0)];
        let input = Input {
            bounds: ([0.0, 0.0], [1000.0, 1000.0]),
            nogo: vec![region.clone()],
            walls: vec![WallPiece { footprint: vec![wall.clone()], ..WallPiece::default() }],
            ..Input::default()
        };
        let node = square_node(NodeKind::Area, [500.0, 500.0], 6.0, vec![]);
        let b = node_boundary(&input, &node, &[], Some(30.0));
        for (what, ring) in [("no-go region", &region), ("wall", &wall)] {
            let near: Vec<f64> = b.iter().map(|&p| crate::raster::seg_dist_ring(p, ring)).filter(|&d| d <= FOLLOW).collect();
            assert!(near.len() >= 2, "the Boundary does not reach the {what}: {b:?}");
            assert!(near.iter().all(|&d| d < 1e-6), "points beside the {what}, not on it: {near:?}");
        }
    }
    /// Every rectangle is at most `MAX_ASPECT` times longer than wide; none but a capture's, a gate's or an entry is under
    /// `MIN_NODE_AREA`.
    #[test]
    fn boxes_are_neither_thin_nor_tiny() {
        let l = generate(&town());
        for n in &l.nodes {
            let (w, h) = (dist(n.bbox[0], n.bbox[1]), dist(n.bbox[1], n.bbox[2]));
            assert!(w.max(h) <= MAX_ASPECT * w.min(h) + 1.0, "{w} x {h}");
            let held = n.kind == NodeKind::Entry || [[500.0, 500.0]].iter().any(|&c| inside(c, &n.bbox));
            let at_gate = dist(n.centre, [510.0, 300.0]) < 60.0;
            assert!(w * h >= MIN_NODE_AREA || held || at_gate, "{w} x {h} at {:?}", n.centre);
        }
    }
}
