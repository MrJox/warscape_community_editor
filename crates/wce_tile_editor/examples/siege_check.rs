//! Generate SiegeAI (docs/plans/siege_ai.md) on the kit's tiles, next to CA's layouts: per tile, what was made, what the checks find in
//! ours and in CA's, and an SVG of each (`<out>/<tile>_ours.svg`, `_ca.svg`).
//!
//!   cargo run --release -p wce_tile_editor --example siege_check -- <game folder> <out folder> <tile folder>... [--mods a.pack;b.pack]
//!
//! A tile folder is a variation's (holding tile.ted, or tile.wce: a project's, Rome 2's extracted tiles) or any folder above: every one
//! under it is taken. `$WCE_GAME_KEY` picks the game. `$SIEGE_NOTES` lists every note of the checks (with the SVGs' origin, to find a
//! place in them), `$SIEGE_SNAP` how far our Boundaries' points are from the no-go regions' and fort pieces' outlines.
//! `$SIEGE_NO_CAPTURES` only compares the perimeter found without the capture points with the normal one (`=full`: draws that layout).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use wce_siege::check::{check, check_captures};
use wce_tile::tile_project::TileProject;
use wce_tile_editor::tile_document::TileDocument;
use wce_vfs::files::Files;
use wce_vfs::{Config, GameProfile, Vfs};

fn tiles(dir: &Path, out: &mut Vec<PathBuf>) {
    if wce_tile::tile_project::has_tile(dir) {
        out.push(dir.to_path_buf());
        return;
    }

    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subs: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    for s in subs {
        tiles(&s, out);
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mods = args.iter().position(|a| a == "--mods").and_then(|i| args.get(i + 1)).cloned();
    let positional: Vec<&String> =
        args.iter().enumerate().filter(|(i, a)| *a != "--mods" && (*i == 0 || args[i - 1] != "--mods")).map(|(_, a)| a).collect();
    let [game, out, dirs @ ..] = positional.as_slice() else {
        return Err("usage: siege_check <game folder> <out folder> <tile folder>... [--mods a.pack;b.pack]".to_owned());
    };

    // `$WCE_GAME_KEY` picks the game (Attila by default).
    let mut config = Config::new(PathBuf::from(game), GameProfile::from_env().clone());
    config.mod_packs = mods.map(|m| m.split(';').filter(|s| !s.is_empty()).map(str::to_owned).collect());
    let files: Arc<dyn Files> = Arc::new(Vfs::mount(&config).map_err(|e| e.to_string())?);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;

    let mut list = vec![];
    for d in dirs {
        tiles(Path::new(d), &mut list);
    }

    let (mut ours_bad, mut ca_bad, mut round_trip_bad) = (0, 0, 0);
    for dir in &list {
        let parts: Vec<String> = dir.components().rev().take(3).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let name = parts.into_iter().rev().collect::<Vec<_>>().join("_");
        let project = match TileProject::open(dir) {
            Ok(p) => p,
            Err(e) => {
                println!("{name}: does not open: {e}");
                continue;
            }
        };

        let mut doc = TileDocument::new(project, Some(files.clone()));
        let t0 = Instant::now();
        // The kit walls laid, as Generate SiegeAI lays them first.
        doc.tile_mut().ensure_kit_layouts();
        let input = doc.tile().siege_input();
        // Buildings naming a capture location the export does not write.
        let sc = doc.tile().tscene();
        for (e, msg) in doc.tile().capture_reference_errors() {
            println!("  capture reference: {} '{}' ({}): {msg}", sc.type_of(e), sc.name(e), sc.get(e, "key").unwrap_or_default());
        }

        // `$SIEGE_NO_CAPTURES`: how well the settlement is found without its capture points (a decompiled tile has none): the share of
        // ground the two perimeters have in common.
        if std::env::var_os("SIEGE_NO_CAPTURES").is_some() {
            let bare = wce_siege::Input { captures: vec![], ..input.clone() };
            // `=full` draws what is generated without them too.
            let full = std::env::var("SIEGE_NO_CAPTURES").is_ok_and(|v| v == "full");
            let (with, without) = (wce_siege::generate::perimeter(&input), wce_siege::generate::perimeter(&bare));
            let g = wce_siege::raster::Grid::new(input.bounds.0, input.bounds.1, 4.0);
            let (mut a, mut b) = (g.mask(), g.mask());
            g.fill_polygon(&mut a, &with);
            g.fill_polygon(&mut b, &without);
            let both = a.iter().zip(&b).filter(|(x, y)| **x && **y).count();
            let either = a.iter().zip(&b).filter(|(x, y)| **x || **y).count();
            println!(
                "{name}: perimeter shared {:.2} ({} fort pieces, {} gates)",
                both as f64 / either.max(1) as f64,
                input.walls.len(),
                input.walls.iter().filter(|w| w.gate).count(),
            );
            let without =
                if full { wce_siege::generate::generate(&bare) } else { wce_siege::Layout { perimeter: without, ..Default::default() } };
            let title = format!("{name}: no captures. {}", without.summary());
            // The normal one over it, dashed (the drawing starts 60 units out of the found one).
            let pts: Vec<[f64; 2]> = without.perimeter.iter().chain(without.approaches.iter().flatten()).copied().collect();
            let lo = pts.iter().fold([f64::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
            let line: String = with.iter().map(|p| format!("{:.1},{:.1} ", p[0] - lo[0] + 60.0, p[1] - lo[1] + 60.0)).collect();
            let extra = format!("<polygon points=\"{line}\" style=\"fill:none;stroke:#0a0;stroke-width:4;stroke-dasharray:12 8\"/></svg>");
            let svg = wce_siege::svg::svg(&bare, &without, 1.0, &title).replace("</svg>", &extra);
            std::fs::write(Path::new(out).join(format!("{name}_bare.svg")), svg).map_err(|e| e.to_string())?;
            continue;
        }

        let t1 = Instant::now();
        let ours = wce_siege::generate::generate(&input);
        if std::env::var_os("SIEGE_SHAPES").is_some() {
            // Open street ground no node or street holds, and the nodes' rectangles: their sizes and how long they are for their width.
            let open = wce_siege::check::uncovered(&ours, &input, 600.0);
            // The layout's drawing with the uncovered pieces over it (yellow).
            let mut svg = wce_siege::svg::svg(&input, &ours, 1.0, &name);
            let pts: Vec<[f64; 2]> = ours.perimeter.iter().chain(ours.approaches.iter().flatten()).copied().collect();
            let lo = pts.iter().fold([f64::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
            let mut extra = String::new();
            for (_, _, rings) in wce_siege::check::uncovered_outlines(&ours, &input, 600.0) {
                // One path per piece, its holes filled even-odd.
                let d: String = rings
                    .iter()
                    .map(|r| {
                        let p: Vec<String> = r.iter().map(|q| format!("{:.1},{:.1}", q[0] - lo[0] + 60.0, q[1] - lo[1] + 60.0)).collect();
                        format!("M{}Z", p.join("L"))
                    })
                    .collect();
                extra.push_str(&format!(
                    "<path d=\"{d}\" style=\"fill:#ff0;fill-opacity:0.6;fill-rule:evenodd;stroke:#a80;stroke-width:1\"/>
"
                ));
            }
            svg = svg.replace("</svg>", &format!("{extra}</svg>"));
            std::fs::write(Path::new(out).join(format!("{name}_uncovered.svg")), svg).map_err(|e| e.to_string())?;
            println!(
                "  uncovered: {} piece(s) of 600 square units or more{}",
                open.len(),
                open.iter().map(|(c, a)| format!(" ({:.0}, {:.0}) {a:.0}", c[0], c[1])).collect::<String>()
            );
            let side = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
            let inside_box = |p: [f64; 2], b: &[[f64; 2]; 4]| wce_siege::raster::inside(p, b);
            let mut small = vec![];
            for (i, n) in ours.nodes.iter().enumerate() {
                let (w, h) = (side(n.bbox[0], n.bbox[1]), side(n.bbox[1], n.bbox[2]));
                if w * h < wce_siege::generate::MIN_NODE_AREA || w.max(h) > 3.0 * w.min(h) {
                    // Why it was kept: the capture it holds, an entry, else (behind a gate, a way up).
                    let why = if input.captures.iter().any(|c| inside_box(c.at, &n.bbox)) {
                        "capture"
                    } else if n.kind == wce_siege::NodeKind::Entry {
                        "entry"
                    } else {
                        "gate/ladder"
                    };
                    small.push(format!(" {i}:{w:.0}x{h:.0} {why} at ({:.0}, {:.0})", n.centre[0], n.centre[1]));
                }
            }
            println!("  boxes under the least area or over 3:1: {}{}", small.len(), small.concat());
            let len = |l: &Vec<[f64; 2]>| l.windows(2).map(|w| side(w[0], w[1])).sum::<f64>();
            let streets: Vec<String> = ours
                .edges
                .iter()
                .filter(|e| e.kind == wce_siege::EdgeKind::Street)
                .map(|e| format!(" {:.0}/{}", len(&e.line), e.sides.iter().map(|s| format!("{:.0}", len(s))).collect::<Vec<_>>().join("|")))
                .collect();
            println!("  streets (line / sides lengths):{}", streets.concat());
        }

        if std::env::var_os("SIEGE_SNAP").is_some() {
            // How far the Boundaries' points near a no-go region or a fort piece are from its outline: a histogram by unit.
            let edge_dist = |p: [f64; 2], rings: &mut dyn Iterator<Item = &Vec<[f64; 2]>>| {
                rings
                    .filter(|r| r.len() >= 2)
                    .flat_map(|r| (0..r.len()).map(move |i| wce_siege::raster::seg_dist(p, r[i], r[(i + 1) % r.len()])))
                    .fold(f64::MAX, f64::min)
            };
            for (what, nogo) in [("no-go", true), ("fort", false)] {
                let mut hist = [0usize; 11];
                for n in &ours.nodes {
                    for &p in &n.boundary {
                        let d = if nogo {
                            edge_dist(p, &mut input.nogo.iter())
                        } else {
                            edge_dist(p, &mut input.walls.iter().flat_map(|w| w.footprint.iter()))
                        };
                        if d <= 10.0 {
                            hist[d.floor() as usize] += 1;
                        }
                    }
                }
                println!("  boundary points by distance to the nearest {what} outline (0..10 units): {hist:?}");
            }
        }

        let t2 = Instant::now();
        let ca = doc.tile().current_siege_layout();
        let (ro, rc) = (check(&ours), check(&ca));
        let (co, cc) = (check_captures(&ours, &input), check_captures(&ca, &input));
        ours_bad += usize::from(!ro.problems.is_empty() || !co.is_empty());
        ca_bad += usize::from(!rc.problems.is_empty() || !cc.is_empty());
        println!(
            "{name}: input {} fort pieces ({} gates, {} 15 m with {} ways up), {} obstacles, {} no-go, {} captures{} in {:.1} s; generated in {:.1} s",
            input.walls.len(),
            input.walls.iter().filter(|w| w.gate).count(),
            input.walls.iter().filter(|w| w.height >= wce_siege::WallPiece::TALL).count(),
            input.walls.iter().filter(|w| w.height >= wce_siege::WallPiece::TALL).map(|w| w.access.len()).sum::<usize>(),
            input.obstacles.len(),
            input.nogo.len(),
            input.captures.len(),
            if input.sea.is_some() { ", sea" } else { "" },
            (t1 - t0).as_secs_f64(),
            (t2 - t1).as_secs_f64(),
        );
        println!("  ours: {}", ours.summary());
        println!("  CA:   {}", ca.summary());
        for w in &ours.warnings {
            println!("  warning: {w}");
        }

        for (who, r, c) in [("ours", &ro, &co), ("CA", &rc, &cc)] {
            for p in r.problems.iter().chain(c.iter()).take(6) {
                println!("  {who} problem: {p}");
            }

            if r.problems.len() + c.len() > 6 {
                println!("  {who}: {} more problems", r.problems.len() + c.len() - 6);
            }

            // The notes by kind (what follows the subject: "nodes 3 and 5: their Boundaries overlap").
            let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for n in &r.notes {
                let kind = n.split_once(": ").map_or(n.as_str(), |(_, k)| k);
                *kinds.entry(kind.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect::<String>()).or_default() += 1;
            }

            if std::env::var_os("SIEGE_NOTES").is_some() {
                for n in &r.notes {
                    println!("  {who} note: {n}");
                }
                let layout = if who == "ours" { &ours } else { &ca };
                let pts: Vec<[f64; 2]> = layout.perimeter.iter().chain(layout.approaches.iter().flatten()).copied().collect();
                let lo = pts.iter().fold([f64::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
                println!("  {who} svg origin: ({:.0}, {:.0})", lo[0] - 60.0, lo[1] - 60.0);
            }

            for (k, n) in kinds {
                println!("  {who}: {n} x {k}");
            }
        }

        let o = Path::new(out);
        let write = |file: String, layout: &wce_siege::Layout, who: &str| {
            let title = format!("{name}: {who}. {}", layout.summary());
            std::fs::write(o.join(file), wce_siege::svg::svg(&input, layout, 1.0, &title)).map_err(|e| e.to_string())
        };
        write(format!("{name}_ours.svg"), &ours, "generated")?;
        write(format!("{name}_ca.svg"), &ca, "CA")?;

        // Into the document: what it then exports is what was generated (the old layout out of the export), and it survives a save.
        if ours.perimeter.len() >= 3 && !ours.nodes.is_empty() {
            let made = doc.generate_siege_ai()?;
            let back = doc.tile().current_siege_layout();
            let same = back.nodes.len() == made.nodes.len()
                && back.edges.len() == made.edges.len()
                && back.approaches.len() == made.approaches.len()
                && back.defender.polygons.len() == made.defender.polygons.len()
                && back.attacker.polygons.len() == made.attacker.polygons.len()
                && back.nodes.iter().zip(&made.nodes).all(|(a, b)| {
                    a.kind == b.kind && a.bbox.iter().zip(&b.bbox).all(|(p, q)| (p[0] - q[0]).abs() < 0.01 && (p[1] - q[1]).abs() < 0.01)
                });
            if !same {
                round_trip_bad += 1;
                println!("  document: exports {} (generated {})", back.summary(), made.summary());
            }

            // The zones the tile had that overlap the generated ones are out of the export; ones overlapping only each other stay (the
            // check pass reports them).
            let overlaps: Vec<String> = check(&back).problems.into_iter().filter(|p| p.starts_with("battlefield zones")).collect();
            if !overlaps.is_empty() {
                println!(
                    "  document: {} pair(s) of its {} exported zones overlap, e.g. {}",
                    overlaps.len(),
                    back.wall_zones.len(),
                    overlaps[0]
                );
            }

            let text = String::from_utf8_lossy(&doc.tile().tscene().save()).into_owned();
            if wce_tile::ted_scene::TedScene::parse(text.into_bytes()).is_err() {
                round_trip_bad += 1;
                println!("  document: the saved scene does not read back");
            }
        }
    }

    println!("{} tiles: {ours_bad} with problems in ours, {ca_bad} in CA's, {round_trip_bad} not exported as generated", list.len());
    Ok(())
}
