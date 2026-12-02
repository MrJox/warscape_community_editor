//! A campaign map's trade routes at the start against a RenderDoc capture's route draws: every international route of the startpos (its
//! owner, partner, path and segments, the chosen faction's stance to each), and which `trade_routes.ptd` segment each captured draw is
//! (its first curve's control points against every segment's).
//!
//!   WCE_GAME_KEY=rome_2 WCE_GAME_DIR=<game> cargo run --release -p wce_terrain_io --example trade_routes_check -- <map> <faction> [verts]
//!       [lines]
//!
//! `verts`: a draw a line, `<event> <indices> x0 z0 x1 z1 x2 z2 x3 z3` (its first curve: `scripts/re/rd_draw_vertices.py`'s first vertex,
//! POSITION = P0 P1, TEXCOORD0 = P2 P3). `lines`: every captured curve, borders and routes (see [`lines`]). `WCE_SEGS=a,b,..` prints
//! those segments' curve ends, `WCE_SEG_POINTS=<file>` writes every route segment's points (to test them against a capture's camera).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use rpfm_lib::files::Decodeable;
use wce_terrain_io::attila::diplomacy::Diplomacy;
use wce_terrain_io::attila::overlay;
use wce_terrain_io::attila::trade_routes::{decode_ptd, start_routes};
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = a.first().map_or("main_rome_map", String::as_str);
    let faction = a.get(1).map_or("rom_rome", String::as_str);
    let game_dir = PathBuf::from(std::env::var("WCE_GAME_DIR").expect("WCE_GAME_DIR"));
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(&game_dir, game.clone());
    cfg.mod_packs = Some(vec![]);
    let vfs = Vfs::mount(&cfg).expect("vfs");
    let schema =
        rpfm_lib::schema::Schema::load(&wce_foundation::settings::rpfm_schema_path(&game).expect("an rpfm schema"), None).expect("schema");
    let list = |p: &str| vfs.list(p, "").iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let read = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
    let startpos = |p: &str| read(p).or_else(|| std::fs::read(game_dir.join("data").join(p)).ok());

    let start = wce_terrain_io::attila::start::find(&schema, map, &list, &read, &startpos).expect("start");
    println!("campaign {}", start.campaign);
    let esf = rpfm_lib::files::esf::ESF::decode(&mut std::io::Cursor::new(&start.startpos), &None).expect("esf");
    let rpfm_lib::files::esf::NodeType::Record(root) = esf.root_node() else { panic!("root") };
    let d = Diplomacy::read(root.as_ref()).expect("diplomacy");
    let player = d.faction_id(faction).expect("faction");
    let map_data = read(&format!("campaign_maps/{map}/map_data.esf")).expect("map_data");
    let grid = overlay::grid_of(&map_data).expect("grid");
    println!(
        "grid {} x {}, world {:?}, point scales {} {}",
        grid.cols,
        grid.rows,
        wce_terrain_io::attila::cities::world_bounds(&map_data),
        grid.trade_x,
        grid.trade_z
    );
    let ptd = decode_ptd(&read(&overlay::ptd_path(map)).expect("ptd")).expect("decode ptd");
    println!("ptd: {} keys, {} segments, tables {} / {}", ptd.keys.len(), ptd.segments.len(), ptd.tables[0].len(), ptd.tables[1].len());

    // WCE_SEGS=a,b,..: those segments' curves' end points.
    for s in std::env::var("WCE_SEGS").unwrap_or_default().split(',').filter_map(|x| x.parse::<usize>().ok()) {
        let ends: Vec<String> =
            ptd.curves(s, grid.trade_x, grid.trade_z).iter().map(|c| format!("({:.1}, {:.1})", c[3].0, c[3].1)).collect();
        println!("segment {s} flags {:?}: {}", ptd.segments.get(s).map(|x| x.flags), ends.join(" "));
    }
    let region: HashMap<u32, &str> = d.regions.iter().map(|r| (r.id, r.key.as_str())).collect();
    let region_owner: HashMap<u32, u32> = d.regions.iter().map(|r| (r.id, r.owner)).collect();
    let routes = start_routes(root.as_ref());
    println!("{} routes", routes.len());
    // segment -> the routes naming it.
    let mut by_segment: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, r) in routes.iter().enumerate() {
        let mut segs = vec![];
        for k in 0..r.path.len().saturating_sub(1) {
            let sea = r.sea == Some((k, k + 1));
            let (ra, rb) = (region.get(&r.path[k]).copied().unwrap_or("?"), region.get(&r.path[k + 1]).copied().unwrap_or("?"));
            if let Some(refs) = ptd.leg(usize::from(sea), ra, rb) {
                segs.extend(refs.iter().map(|x| (x >> 1) as usize));
            }
        }
        for &s in &segs {
            by_segment.entry(s).or_default().push(i);
        }
        let pts: Vec<(f64, f64)> =
            segs.iter().flat_map(|&s| ptd.curves(s, grid.trade_x, grid.trade_z)).flat_map(|c| [c[0], c[3]]).collect();
        let lo = pts.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
        let hi = pts.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        let first_owner = r.path.first().and_then(|p| region_owner.get(p)).copied().unwrap_or(u32::MAX);
        let last_owner = r.path.last().and_then(|p| region_owner.get(p)).copied().unwrap_or(u32::MAX);
        println!(
            "  #{i} {} -> {} (stance to owner {:?}, to partner {:?}); path {:?} owners {} .. {}; sea {:?}; extent {lo:.1?} - {hi:.1?}; segments {:?}",
            d.faction_key(r.owner),
            d.faction_key(r.partner),
            d.stance(player, r.owner),
            d.stance(player, r.partner),
            r.path.iter().map(|p| region.get(p).copied().unwrap_or("?")).collect::<Vec<_>>(),
            d.faction_key(first_owner),
            d.faction_key(last_owner),
            r.sea,
            segs
        );
    }

    if let Some(path) = a.get(3) {
        let o = overlay::read(&schema, map, Some(faction), game.map.campaign_all_trade_routes, &list, &read, &startpos).expect("overlay");
        println!("overlay: {} chains, {} route segments drawn", o.borders.len(), o.trade_routes.iter().filter(|s| s.drawn).count());
        lines(path, &o);
    }
    // WCE_SEG_POINTS=<file>: every route segment's points (each curve at t = 0, 0.25 .. 1), a line a segment: `<segment> <flag 0>
    // <routes, comma-separated> x z x z ..`.
    if let Ok(out) = std::env::var("WCE_SEG_POINTS") {
        let mut text = String::new();
        for (s, rs) in &by_segment {
            let mut line =
                format!("{s} {} {}", ptd.segments[*s].flags[0], rs.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
            for c in ptd.curves(*s, grid.trade_x, grid.trade_z) {
                for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let u = 1.0 - t;
                    let b = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    let x: f64 = (0..4).map(|i| b[i] * c[i].0).sum();
                    let z: f64 = (0..4).map(|i| b[i] * c[i].1).sum();
                    line.push_str(&format!(" {x:.3} {z:.3}"));
                }
            }
            text.push_str(&line);
            text.push('\n');
        }
        std::fs::write(&out, text).expect("write");
    }
    let Some(verts) = a.get(2) else { return };
    let text = std::fs::read_to_string(verts).expect("verts");
    let all: Vec<(usize, Vec<[f64; 8]>)> =
        (0..ptd.segments.len()).map(|s| (s, ptd.curves(s, grid.trade_x, grid.trade_z).iter().map(flat).collect())).collect();
    for line in text.lines() {
        let w: Vec<f64> = line.split_whitespace().map(|x| x.parse().unwrap_or(f64::NAN)).collect();
        if w.len() < 10 {
            continue;
        }
        let cp: [f64; 8] = std::array::from_fn(|i| w[2 + i]);
        let best = all
            .iter()
            .flat_map(|(s, cs)| cs.iter().enumerate().map(move |(k, c)| (*s, k, c)))
            .map(|(s, k, c)| {
                let fwd: f64 = (0..8).map(|i| (c[i] - cp[i]).abs()).fold(0.0, f64::max);
                let rev: f64 =
                    (0..4).map(|j| (c[6 - 2 * j] - cp[2 * j]).abs().max((c[7 - 2 * j] - cp[2 * j + 1]).abs())).fold(0.0, f64::max);
                (s, k, fwd.min(rev), rev < fwd)
            })
            .min_by(|x, y| x.2.total_cmp(&y.2));
        let Some((s, k, err, rev)) = best else { continue };
        println!(
            "event {} ({} indices): segment {s} curve {k}{} off {err:.2e}, flags {:?}, routes {:?}",
            w[0],
            w[1],
            if rev { " reversed" } else { "" },
            ptd.segments[s].flags,
            by_segment.get(&s)
        );
    }
}

/// Every captured curve (`lines`: a curve a line, `<event> <indices> x0 z0 .. x3 z3 <half width> <uv offset> <uv scale>`) against the
/// nearest of ours (the overlay's border curves for the half width 0.225, the drawn trade-route curves for 0.05): the worst control point
/// error per class, and the draws whose colour class we would give.
fn lines(path: &str, o: &overlay::CampaignOverlay) {
    let text = std::fs::read_to_string(path).expect("lines");
    let border: Vec<[f64; 8]> = o.borders.iter().flat_map(|b| b.curves.iter().map(cp8)).collect();
    let route: Vec<[f64; 8]> = o.trade_routes.iter().filter(|s| s.drawn).flat_map(|s| s.curves.iter().map(cp8)).collect();
    let mut worst: BTreeMap<&str, (usize, f64, String)> = BTreeMap::new();
    let mut spread: BTreeMap<&str, [usize; 5]> = BTreeMap::new();
    for line in text.lines() {
        let w: Vec<f64> = line.split_whitespace().map(|x| x.parse().unwrap_or(f64::NAN)).collect();
        if w.len() < 13 {
            continue;
        }
        let cp: [f64; 8] = std::array::from_fn(|i| w[2 + i]);
        let (class, ours) = if (w[10] - 0.05).abs() < 1e-3 { ("route", &route) } else { ("border", &border) };
        let err = ours.iter().map(|c| (0..8).map(|i| (c[i] - cp[i]).abs()).fold(0.0, f64::max)).fold(f64::INFINITY, f64::min);
        let bin = [1e-4, 1e-2, 0.1, 1.0].iter().position(|&x| err < x).unwrap_or(4);
        spread.entry(class).or_default()[bin] += 1;
        let e = worst.entry(class).or_insert((0, 0.0, String::new()));
        e.0 += 1;
        if err > e.1 {
            *e = (e.0, err, format!("event {} {:?}", w[0], cp));
        }
    }
    for (class, (n, err, at)) in worst {
        println!("{class}: {n} curves, worst control point error {err:.3e} ({at})");
        println!("  errors < 1e-4, 1e-2, 0.1, 1, more: {:?}", spread[class]);
    }
}

fn cp8(c: &wce_terrain_io::attila::borders::BorderCurve) -> [f64; 8] {
    std::array::from_fn(|i| f64::from(c.cp[i / 2][i % 2]))
}

fn flat(c: &wce_terrain_io::attila::border_fit::Cubic) -> [f64; 8] {
    [c[0].0, c[0].1, c[1].0, c[1].1, c[2].0, c[2].1, c[3].0, c[3].1]
}
