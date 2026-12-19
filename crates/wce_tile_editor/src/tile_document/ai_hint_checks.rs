//! The tile's AI hints as Attila's engine reads them (docs/re/battle_ai.md): what it drops when the battle loads, what it loads and never
//! uses, the approach and deployment lines no army can use, and the fort perimeter the siege needs. Part of the check pass
//! (`checks.rs`).
//!
//! Scene units (x, z) throughout; the markers the game reads hold half of them.

use wce_siege::{P, ZoneKind};

use super::TileDocument;
use super::siege::{exported, world_points};

/// The hint types the game drops when the battle loads (`FUN_10287560`'s first pass) and no other reader takes: no effect.
pub(crate) const DROPPED: &[&str] = &[
    "AIH_DEFENSIVE_LINE",
    "AIH_DEAD_GROUND",
    "AIH_IMPASSIBLE",
    "AIH_TOWN_CLUSTER",
    "AIH_CHOKE_POINT",
    "AIH_GOOD_CAVALRY_GROUND",
    "AIH_COVER",
    "AIH_AMBUSH_BUILDINGS",
    "AIH_REDOUBT",
    "AIH_SUITABLE_DEPLOYABLE_GABIONADE",
    "AIH_SUITABLE_DEPLOYABLE_FOUGASSE",
    "AIH_SUITABLE_DEPLOYABLE_CHEVAUX_DE_FRISE",
    "AIH_SUITABLE_DEPLOYABLE_EARTHWORKS",
    "AIH_FORDING_POINT",
    "AIH_CAPTURE_POINT_MAJOR",
    "AIH_CAPTURE_POINT_MINOR",
];

/// The siege graph's types: read from the siege AI nodes and edges, never from a plain AI hint polygon.
pub(crate) const SIEGE_GRAPH: &[&str] = &[
    "AIH_SIEGE_AREA_NODE",
    "AIH_SIEGE_INTERSECTION_NODE",
    "AIH_SIEGE_STREET_EDGE",
    "AIH_SIEGE_WALL_AREA_NODE",
    "AIH_SIEGE_AREA_CONNECTION_EDGE",
    "AIH_SIEGE_WALL_EDGE",
    "AIH_SIEGE_ENTRY_NODE",
    "AIH_SIEGE_PALISADE_EDGE",
];

/// Loaded, then read by nothing but the debug draw.
const NEVER_READ: &[&str] = &["AIH_BEACH_LANDING_FORT_APPROACH"];

/// Loaded and used (the battle AI's terrain analyser, `TA_ANALYSER_AI_HINTS::analyse`, reads the map's hints directly).
const USED: &[&str] = &[
    "AIH_DEFENSIVE_HILL",
    "AIH_BRIDGE_CROSSING",
    "AIH_COVER_LINE",
    "AIH_AMBUSH_MELEE_LINE",
    "AIH_AMBUSH_MISSILE_LINE",
    "AIH_AMBUSH_CAVALRY_LINE",
    "AIH_AMBUSH_ASSAULT_AREA",
    "AIH_AMBUSH_FIREBALL_LINE",
    "AIH_SUITABLE_GROUND_BOMBARDMENT",
    "AIH_AMBUSH_FOREST",
    "AIH_FORT_APPROACH",
    "AIH_BEACH_LANDING",
    "AIH_RIVER_EDGE",
    "AIH_AMBUSH_DEFENDER_INITIAL_PATH",
    "AIH_FORT_PERIMETER",
    "AIH_DEFAULT_DEPLOYMENT_LINE",
];

/// Types kept only with 3 points or more (areas).
const AREAS: &[&str] = &["AIH_DEFENSIVE_HILL", "AIH_AMBUSH_FOREST"];

/// Types kept only when every segment is on the battlefield (the others: when one is).
const ALL_INSIDE: &[&str] = &[
    "AIH_DEFENSIVE_HILL",
    "AIH_BRIDGE_CROSSING",
    "AIH_COVER_LINE",
    "AIH_AMBUSH_MELEE_LINE",
    "AIH_AMBUSH_MISSILE_LINE",
    "AIH_AMBUSH_CAVALRY_LINE",
    "AIH_AMBUSH_DEFENDER_INITIAL_PATH",
    "AIH_AMBUSH_ASSAULT_AREA",
    "AIH_AMBUSH_FIREBALL_LINE",
];

/// The shortest hint the game keeps: 0.01 in the markers' units, half a scene unit each.
const MIN_LENGTH: f64 = 0.02;

/// An AI hint as the export writes it.
#[derive(Clone, Debug)]
pub struct Hint {
    /// Its element, to select it.
    pub elem: Option<usize>,
    pub name: String,
    pub kind: String,
    pub closed: bool,
    /// On the ground (x, z), scene units, in the file's order.
    pub points: Vec<P>,
}

/// A deployment zone group: its polygons with their kinds.
pub type Zone = Vec<(ZoneKind, Vec<P>)>;

/// What the game will do differently from what the hint says.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub elem: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub problems: Vec<Problem>,
    /// The hint types with no effect in Attila and how many the tile has (CA's own tiles have many: a note, not a problem).
    pub no_effect: Vec<(String, usize)>,
}

impl Report {
    /// The note about the hints with no effect, if there are any.
    pub fn no_effect_note(&self) -> Option<String> {
        (!self.no_effect.is_empty()).then(|| {
            let list = self.no_effect.iter().map(|(k, n)| format!("{k} x{n}")).collect::<Vec<_>>().join(", ");
            format!("AI hints with no effect in Attila's battles (dropped on load or never read): {list}")
        })
    }
}

/// A siege graph node or edge as the export writes it: a record in `ai_hint_polyline_list_marker.markers` with a polyline per
/// `SIEGE_AI_POLYGON_INSTANCE` under it.
#[derive(Clone, Debug)]
pub struct SiegeItem {
    pub elem: Option<usize>,
    pub name: String,
    /// Its `type` (`SANT_*`, `SAET_*`).
    pub kind: String,
    /// Its exported siege AI polygons.
    pub polygons: usize,
}

/// The siege graph's nodes and edges with no polygon: the game reads the first polyline of every record without checking the list is
/// empty, and crashes when the battle loads (docs/re/siege_ai.md).
pub fn siege_graph_problems(items: &[SiegeItem]) -> Vec<Problem> {
    items
        .iter()
        .filter(|i| i.polygons == 0)
        .map(|i| Problem {
            elem: i.elem,
            text: format!("{} \"{}\": no siege AI polygon under it: the game crashes when the battle loads", i.kind, i.name),
        })
        .collect()
}

/// A battlefield zone (`ZONE_POLYGON_INSTANCE`, a template in `zones.xml`) as the export writes it.
#[derive(Clone, Debug)]
pub struct BattlefieldZone {
    pub elem: Option<usize>,
    pub name: String,
    /// On the ground (x, z), scene units.
    pub points: Vec<P>,
}

/// The battlefield zones sharing ground, a problem per pair (on the later one). The game files a building under one zone only, the
/// last made: when a gate opens or closes it rebuilds the building's positions and tells that zone alone, the others keep pointers to
/// the freed ones and the battle crashes when units are ordered onto them, minutes in (docs/re/siege_ai.md).
pub fn zone_overlap_problems(zones: &[BattlefieldZone]) -> Vec<Problem> {
    let at = |z: &BattlefieldZone| z.points.first().map_or(String::new(), |p| format!(" at ({:.0}, {:.0})", p[0], p[1]));
    let mut out = vec![];
    for (j, b) in zones.iter().enumerate() {
        for a in &zones[..j] {
            if wce_siege::raster::polygons_overlap(&a.points, &b.points) {
                out.push(Problem {
                    elem: b.elem,
                    text: format!(
                        "battlefield zone \"{}\"{} overlaps zone \"{}\"{}: a building in both can crash the battle after a gate opens \
                         or closes (keep zones apart, or take one out of the export)",
                        b.name,
                        at(b),
                        a.name,
                        at(a)
                    ),
                });
            }
        }
    }

    out
}

/// The points the game gets: a closed hint repeats its first point at the end (the compile's).
fn effective(h: &Hint) -> Vec<P> {
    let mut p = h.points.clone();
    if h.closed && p.len() >= 2 {
        p.push(p[0]);
    }

    p
}

fn length(p: &[P]) -> f64 {
    p.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum()
}

/// Whether any part of the segment `a`-`b` is in the rectangle (the game's `LINE_2::intersects(AABB_2)`): clipped to each slab in turn.
fn segment_meets_rect(a: P, b: P, (lo, hi): (P, P)) -> bool {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for axis in 0..2 {
        let d = b[axis] - a[axis];
        if d == 0.0 {
            if a[axis] < lo[axis] || a[axis] > hi[axis] {
                return false;
            }
            continue;
        }

        let (u, v) = ((lo[axis] - a[axis]) / d, (hi[axis] - a[axis]) / d);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
        if t0 > t1 {
            return false;
        }
    }

    true
}

/// Whether a point is in a zone group as the game counts it (`FUN_10dc3b60`): +1 for each additive polygon holding it, -1 for each
/// subtractive one, more than 0 needed. The guerrilla exclusions do not count.
pub fn in_zone(p: P, zone: &Zone) -> bool {
    let n: i32 = zone
        .iter()
        .map(|(k, poly)| match k {
            ZoneKind::Additive if wce_siege::raster::inside(p, poly) => 1,
            ZoneKind::Subtractive if wce_siege::raster::inside(p, poly) => -1,
            _ => 0,
        })
        .sum();
    n > 0
}

/// Checks the hints. `bounds` is the tile (the battle's playable area is not known here: a hint off the tile is taken for one off the
/// battlefield; none when the tile's size is not known, not checked); `zones` the tile's deployment zone groups (none: the map's, not
/// checked); `siege` whether the tile has a siege graph. Whether the map is an ambush (its defender's initial path) is the map's: its
/// tiles share the ambush hints.
pub fn check(hints: &[Hint], zones: &[Zone], bounds: Option<(P, P)>, siege: bool) -> Report {
    let mut r = Report::default();
    let mut no_effect = std::collections::BTreeMap::<String, usize>::new();
    let mut problems = vec![];
    let problem = |problems: &mut Vec<Problem>, h: &Hint, what: String| {
        let at = h.points.first().map_or(String::new(), |p| format!(" at ({:.0}, {:.0})", p[0], p[1]));
        problems.push(Problem { elem: h.elem, text: format!("{} \"{}\"{at}: {what}", h.kind, h.name) });
    };

    for h in hints {
        let kind = h.kind.as_str();
        if DROPPED.contains(&kind) || NEVER_READ.contains(&kind) {
            *no_effect.entry(h.kind.clone()).or_default() += 1;
            continue;
        }

        if SIEGE_GRAPH.contains(&kind) {
            problem(
                &mut problems,
                h,
                "a siege graph type on a plain AI hint polygon: the game drops it (the siege graph is its nodes and edges)".into(),
            );
            continue;
        }

        if !USED.contains(&kind) {
            problem(&mut problems, h, "not a hint type the game knows: written as AIH_DEFENSIVE_LINE, which it drops".into());
            continue;
        }

        let pts = effective(h);
        let need = if AREAS.contains(&kind) { 3 } else { 2 };
        if pts.len() < need {
            problem(&mut problems, h, format!("{} point(s), the game needs {need}: dropped", pts.len()));
            continue;
        }

        if length(&pts) < MIN_LENGTH {
            problem(&mut problems, h, "shorter than the game's minimum (0.01 in its units): dropped".into());
            continue;
        }

        // The battlefield test, per segment: any part of it on the playable area (`TA_ANALYSER_AI_HINTS::analyse`).
        let on: Vec<bool> = match bounds {
            Some(b) => pts.windows(2).map(|w| segment_meets_rect(w[0], w[1], b)).collect(),
            None => vec![true],
        };
        if ALL_INSIDE.contains(&kind) {
            if on.iter().any(|o| !o) {
                problem(
                    &mut problems,
                    h,
                    "a segment wholly off the tile: the game keeps this type only when every segment reaches the battlefield".into(),
                );
                continue;
            }
        } else if !on.iter().any(|&o| o) {
            problem(&mut problems, h, "off the tile: the game drops it when no part is on the battlefield".into());
            continue;
        }

        // An army deploys from an approach or deployment line only when its midpoint is in its own zone.
        if matches!(kind, "AIH_FORT_APPROACH" | "AIH_DEFAULT_DEPLOYMENT_LINE") && !zones.is_empty() {
            let (a, b) = (h.points[0], h.points[h.points.len() - 1]);
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            if !zones.iter().any(|z| in_zone(mid, z)) {
                problem(
                    &mut problems,
                    h,
                    format!(
                        "its midpoint ({:.0}, {:.0}) is in no deployment zone (additive and not subtractive): no army deploys from it",
                        mid[0], mid[1]
                    ),
                );
            }
        }
    }

    // The fort: made from the first perimeter only, with 4 points or more; none and the battle is a field battle.
    let perimeters: Vec<&Hint> = hints.iter().filter(|h| h.kind == "AIH_FORT_PERIMETER").collect();
    match perimeters.first() {
        None if siege => problems.push(Problem {
            elem: None,
            text: "a siege graph but no AIH_FORT_PERIMETER: the game makes no fort, the siege plays as a field battle (and can crash)"
                .into(),
        }),
        Some(&p) if effective(p).len() < 4 => problem(
            &mut problems,
            p,
            "the first fort perimeter has fewer than 4 points: the game makes no fort from it, the siege plays as a field battle".into(),
        ),
        _ => {}
    }

    for &p in perimeters.iter().skip(1) {
        problem(&mut problems, p, "a second fort perimeter: the game uses only the first one in the file".into());
    }

    r.problems = problems;
    r.no_effect = no_effect.into_iter().collect();
    r
}

impl TileDocument {
    /// The tile's AI hints checked against what the game does with them ([`check`]): its exported `AI_HINT_POLYGON_INSTANCE`s, its
    /// deployment zones and whether it has a siege graph; and its exported siege nodes and edges ([`siege_graph_problems`]). The hints an
    /// export adds (rivers', roads') are made to the rules and not read.
    pub fn ai_hint_report(&self) -> Report {
        let t = self.tile();
        let sc = t.tscene();
        let u = t.unit();
        let hints: Vec<Hint> = sc
            .find_all("AI_HINT_POLYGON_INSTANCE")
            .into_iter()
            .filter(|&e| exported(sc, e))
            .map(|e| Hint {
                elem: Some(e),
                name: sc.name(e),
                kind: sc.get(e, "hint_type").unwrap_or_default(),
                closed: sc.get(e, "polygon_closed").as_deref() == Some("1"),
                points: world_points(sc, e),
            })
            .collect();
        let zones: Vec<Zone> = t.deployment_zones().into_iter().map(|(_, d)| d.polygons).collect();
        let siege = sc.find_all("SiegeAINodeInstance").into_iter().any(|e| exported(sc, e));
        // Without a tile database entry the size is a guess: not checked.
        let bounds = t.project.info.found.then(|| ([0.0, 0.0], [t.extent_x() * u, t.extent_z() * u]));
        let mut r = check(&hints, &zones, bounds, siege);

        let mut graph: Vec<usize> = ["SiegeAINodeInstance", "SiegeAIEdgeInstance"].into_iter().flat_map(|c| sc.find_all(c)).collect();
        graph.sort_unstable();
        let items: Vec<SiegeItem> = graph
            .into_iter()
            .filter(|&e| exported(sc, e))
            .map(|e| SiegeItem {
                elem: Some(e),
                name: sc.name(e),
                kind: sc.get(e, "type").unwrap_or_else(|| sc.type_of(e).to_owned()),
                polygons: sc.children(e).into_iter().filter(|&c| sc.type_of(c) == "SIEGE_AI_POLYGON_INSTANCE").count(),
            })
            .collect();
        r.problems.extend(siege_graph_problems(&items));

        let zones: Vec<BattlefieldZone> = sc
            .find_all("ZONE_POLYGON_INSTANCE")
            .into_iter()
            .filter(|&e| exported(sc, e))
            .map(|e| BattlefieldZone { elem: Some(e), name: sc.name(e), points: world_points(sc, e) })
            .collect();
        r.problems.extend(zone_overlap_problems(&zones));

        // A siege map (one with a siege AI graph) holds a major capture location: what the attacker takes to win.
        let major = sc
            .find_all("CaptureLocationInstance")
            .into_iter()
            .any(|e| exported(sc, e) && sc.get(e, "type").as_deref() == Some("CLT_MAJOR"));
        if siege && !major {
            r.problems.push(Problem {
                elem: None,
                text: "a siege map (it has a siege AI graph) without a major capture location (a CaptureLocationInstance of type CLT_MAJOR,                        exported): a siege needs one"
                    .to_owned(),
            });
        }

        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(kind: &str, points: &[P]) -> Hint {
        Hint { elem: None, name: "h".into(), kind: kind.into(), closed: false, points: points.to_vec() }
    }

    const TILE: Option<(P, P)> = Some(([0.0, 0.0], [1000.0, 1000.0]));

    fn square(lo: f64, hi: f64) -> Vec<P> {
        vec![[lo, lo], [hi, lo], [hi, hi], [lo, hi]]
    }

    #[test]
    fn dropped_and_unused_types_are_a_note_only() {
        let r = check(
            &[
                hint("AIH_IMPASSIBLE", &square(10.0, 20.0)),
                hint("AIH_BEACH_LANDING_FORT_APPROACH", &[[1.0, 1.0], [5.0, 5.0]]),
                hint("AIH_COVER_LINE", &[[1.0, 1.0], [5.0, 5.0]]),
            ],
            &[],
            TILE,
            false,
        );
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert_eq!(r.no_effect, vec![("AIH_BEACH_LANDING_FORT_APPROACH".into(), 1), ("AIH_IMPASSIBLE".into(), 1)]);
    }

    #[test]
    fn points_length_and_battlefield() {
        let r = check(
            &[
                hint("AIH_RIVER_EDGE", &[[1.0, 1.0]]),
                hint("AIH_AMBUSH_FOREST", &[[1.0, 1.0], [9.0, 9.0]]),
                hint("AIH_RIVER_EDGE", &[[1.0, 1.0], [1.005, 1.0]]),
                hint("AIH_RIVER_EDGE", &[[-50.0, 1.0], [-10.0, 1.0]]),
                hint("AIH_AMBUSH_DEFENDER_INITIAL_PATH", &[[10.0, 10.0], [-20.0, -20.0], [-40.0, -40.0]]),
                hint("AIH_RIVER_EDGE", &[[-50.0, 1.0], [10.0, 1.0]]),
                hint("AIH_NONSENSE", &[[1.0, 1.0], [5.0, 5.0]]),
                // Both ends off the tile, the segment across it: on the battlefield.
                hint("AIH_COVER_LINE", &[[-10.0, 500.0], [1010.0, 500.0]]),
            ],
            &[],
            TILE,
            false,
        );
        let texts: Vec<_> = r.problems.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts.len(), 6, "{texts:?}");
        assert!(texts[0].contains("1 point(s), the game needs 2"));
        assert!(texts[1].contains("needs 3"));
        assert!(texts[2].contains("shorter"));
        assert!(texts[3].contains("off the tile"));
        assert!(texts[4].contains("a segment wholly off the tile"));
        assert!(texts[5].contains("not a hint type"));
    }

    #[test]
    fn approach_midpoints_need_a_zone() {
        let zone: Zone = vec![(ZoneKind::Additive, square(0.0, 400.0)), (ZoneKind::Subtractive, square(100.0, 300.0))];
        let r = check(
            &[
                hint("AIH_FORT_APPROACH", &[[10.0, 50.0], [90.0, 50.0]]),
                hint("AIH_FORT_APPROACH", &[[150.0, 200.0], [250.0, 200.0]]),
                hint("AIH_DEFAULT_DEPLOYMENT_LINE", &[[500.0, 500.0], [600.0, 500.0]]),
                // Its ends in the zone, its middle not: the middle counts.
                hint("AIH_FORT_APPROACH", &[[50.0, 200.0], [350.0, 200.0]]),
            ],
            &[zone],
            TILE,
            false,
        );
        let texts: Vec<_> = r.problems.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
        assert!(texts.iter().all(|t| t.contains("in no deployment zone")));

        // No zones on the tile: the map's, not checked.
        assert!(check(&[hint("AIH_FORT_APPROACH", &[[500.0, 500.0], [600.0, 500.0]])], &[], TILE, false).problems.is_empty());
    }

    #[test]
    fn the_fort_perimeter() {
        let r = check(&[], &[], TILE, true);
        assert!(r.problems[0].text.contains("no AIH_FORT_PERIMETER"));
        assert!(check(&[], &[], TILE, false).problems.is_empty(), "no siege graph: none needed");

        let mut tri = hint("AIH_FORT_PERIMETER", &[[10.0, 10.0], [50.0, 10.0], [30.0, 40.0]]);
        let r = check(std::slice::from_ref(&tri), &[], TILE, true);
        assert!(r.problems[0].text.contains("fewer than 4 points"), "{:?}", r.problems);

        // Closed, the game gets the first point again: 4.
        tri.closed = true;
        let ring = hint("AIH_FORT_PERIMETER", &square(100.0, 200.0));
        let r = check(&[tri, ring], &[], TILE, true);
        assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
        assert!(r.problems[0].text.contains("a second fort perimeter"));
    }

    #[test]
    fn siege_nodes_and_edges_without_a_polygon_are_problems() {
        let item = |kind: &str, polygons| SiegeItem { elem: Some(polygons), name: "n".into(), kind: kind.into(), polygons };
        let p = siege_graph_problems(&[item("SANT_AREA", 1), item("SAET_STREET", 0), item("SAET_WALL", 2), item("SANT_ENTRY", 0)]);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].text.starts_with("SAET_STREET") && p[0].text.contains("crashes"));
        assert_eq!(p[1].elem, Some(0));
    }

    #[test]
    fn an_unknown_size_is_not_checked() {
        let off = hint("AIH_RIVER_EDGE", &[[-50.0, 1.0], [-10.0, 1.0]]);
        assert_eq!(check(std::slice::from_ref(&off), &[], TILE, false).problems.len(), 1);
        assert!(check(&[off], &[], None, false).problems.is_empty());
    }

    #[test]
    fn overlapping_battlefield_zones_are_problems() {
        let zone = |elem, lo: f64| BattlefieldZone { elem: Some(elem), name: format!("z{elem}"), points: square(lo, lo + 10.0) };
        let p = zone_overlap_problems(&[zone(0, 0.0), zone(1, 5.0), zone(2, 10.0), zone(3, 30.0)]);
        // 0-1 and 1-2 overlap; 0-2 only touch at a corner.
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!((p[0].elem, p[1].elem), (Some(1), Some(2)));
        assert!(p[0].text.contains("\"z0\"") && p[0].text.contains("crash"));
    }
}
