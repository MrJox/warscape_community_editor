//! The campaign maps' source: `map.hex` read and written byte for byte, and what is built from it against the game's own files.
//!
//!   cargo run -p wce_terrain_io --example map_source_check -- hex <map.hex>...
//!   cargo run -p wce_terrain_io --example map_source_check -- data <map.hex> <map_data.esf>
//!   cargo run -p wce_terrain_io --example map_source_check -- import <map_data.esf> [<pathfinding.ppd> [<trade_routes.ptd> [<map.hex to compare>]]]
//!   cargo run -p wce_terrain_io --example map_source_check -- ppd <map.hex> <pathfinding.ppd> <db xml folder> <campaign>
//!   cargo run -p wce_terrain_io --example map_source_check -- ptd <map.hex> <trade_routes.ptd>
//!   cargo run -p wce_terrain_io --example map_source_check -- pbd <map.hex> <borders.pbd>
//!   [WCE_MODS=<pack>,...] cargo run -p wce_terrain_io --example map_source_check -- files <game folder> <campaign> <map>
//!   [WCE_MODS=<pack>,...] cargo run -p wce_terrain_io --example map_source_check -- ways <game folder> <campaign> <map>
//!
//! `ptd` compares the stretches by their ends and the routes by their pairs: the game's file repeats its land routes, in an order of
//! its own, which decides the end a stretch is fitted from. `ppd` compares `pathfinding.ppd` section by section (the bridges as a set: their order says nothing), its costs from an Assembly
//! Kit's `raw_data/db` tables. `data` and `import` build `map_data.esf` with the reference's date and theatre and compare all its bytes; a difference prints the
//! first nodes that differ. Exits with 1 on any.

use std::collections::BTreeMap;
use std::time::Instant;

use rayon::prelude::*;
use rpfm_lib::files::esf::{ESF, NodeType};
use rpfm_lib::files::{Decodeable, Encodeable};
use wce_terrain_io::attila::borders::{Pbd, decode_pbd};
use wce_terrain_io::attila::map_source::ai_ways::{self, Crossing, HLP_DATA, Node, Ways};
use wce_terrain_io::attila::map_source::connectivity::restrictions;
use wce_terrain_io::attila::map_source::game_files::GameMap;
use wce_terrain_io::attila::map_source::grid::Grid;
use wce_terrain_io::attila::map_source::ground::Ground;
use wce_terrain_io::attila::map_source::import::import;
use wce_terrain_io::attila::map_source::import_routes::{paint_restrictions, paint_trade_routes};
use wce_terrain_io::attila::map_source::map_data::{Contents, MapModel};
use wce_terrain_io::attila::map_source::map_hex::MapHex;
use wce_terrain_io::attila::map_source::movement_costs::Costs;
use wce_terrain_io::attila::map_source::{border_lines, pathfinding, trade_curves};
use wce_terrain_io::attila::pathfinding::Pathfinding;
use wce_terrain_io::attila::start::CampaignSource;
use wce_terrain_io::attila::trade_routes::{Ptd, PtdSegment, decode_ptd};
use wce_vfs::{Config, GameProfile, Vfs};

fn read(p: &str) -> Vec<u8> {
    std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut ok = true;
    match a[0].as_str() {
        "hex" => {
            for p in &a[1..] {
                let bytes = read(p);
                let same = MapHex::read(&bytes).map(|mut m| {
                    let same = m.write() == bytes;
                    let before = m.cells.clone();
                    m.update_borders();
                    let borders = m.cells.iter().zip(&before).filter(|(a, b)| a.borders() != b.borders()).count();
                    let unknown = before.iter().filter(|c| c.0[8] & 0xF8 != 0 || c.0[9..15].iter().any(|&b| b != 0)).count();
                    (same, format!("major {}, borders that would change {borders}, cells with unknown bits {unknown}", m.major))
                });
                println!("{p}: {same:?}");
                ok &= matches!(same, Ok((true, _)));
            }
        }
        "data" => {
            let m = MapHex::read(&read(&a[1])).expect("map.hex");
            ok = compare(&m, &read(&a[2]));
        }
        "moves" => ok = moves(&MapHex::read(&read(&a[1])).expect("map.hex")),
        "ppd" => ok = compare_ppd(&MapHex::read(&read(&a[1])).expect("map.hex"), &read(&a[2]), &costs(&a[3], &a[4])),
        "ptd" => {
            let bytes = read(&a[2]);
            let reference = decode_ptd(&bytes).expect("trade_routes.ptd");
            assert!(reference.encode() == bytes, "the reference doesn't round-trip");
            let t = Instant::now();
            let built = trade_curves::build(&MapHex::read(&read(&a[1])).expect("map.hex")).expect("build");
            println!("{:.2?}, segments {} / {}", t.elapsed(), built.segments.len(), reference.segments.len());
            if let Some(caime) = a.get(3) {
                ok = built.encode() == read(caime);
                println!("byte for byte CAIME's: {ok}");
            }
            let (same, backwards, other) = stretches(&built, &reference);
            println!("{same} stretches the same, {backwards} fitted from their other end, {other} otherwise");
            ok = built.segments.len() == reference.segments.len() && other <= 1;
            for i in 0..2 {
                let pairs = |p: &Ptd| p.tables[i].iter().map(|r| (r.a, r.b, r.refs.len())).collect::<std::collections::BTreeSet<_>>();
                let (x, y) = (pairs(&built), pairs(&reference));
                println!("table {i}: {} pairs, the game's {} (in {} rows)", x.len(), y.len(), reference.tables[i].len());
                ok &= x == y;
            }
        }
        "pbd" => {
            let m = MapHex::read(&read(&a[1])).expect("map.hex");
            let game = decode_pbd(&read(&a[2])).expect("borders.pbd");
            let built = border_lines::build(&m).expect("build");
            ok = compare_pbd(&built, &game);
        }
        "ways" => ok = compare_ways(&a[1], &a[2], &a[3]),
        "files" => ok = compare_files(&a[1], &a[2], &a[3]),
        "settlements" => {
            let c = Contents::read(&read(&a[1])).expect("map_data.esf");
            let mut shapes = std::collections::BTreeMap::<String, Vec<&str>>::new();
            for r in c.regions.iter().filter(|r| !r.slots.is_empty()) {
                let same = r.slots.iter().filter(|s| **s == r.slots[0]).count();
                let sizes: Vec<usize> = r.slots.iter().map(Vec::len).collect();
                let rest: Vec<_> = r.footprint.iter().filter(|h| !r.slots.iter().flatten().chain(&r.port).any(|s| s == *h)).collect();
                let port_in = r.port.iter().filter(|h| r.slots[0].contains(h)).count();
                let elsewhere = r.footprint.iter().filter(|&&h| c.regions[c.hexes[h].region].name != r.name).count();
                shapes
                    .entry(format!(
                        "footprint {} slots {} ({same} as the main, sizes {sizes:?}) port {} ({port_in} in the main) no slot {} other regions {elsewhere}",
                        r.footprint.len(),
                        r.slots.len(),
                        r.port.len(),
                        rest.len()
                    ))
                    .or_default()
                    .push(&r.name);
            }
            for (s, names) in &shapes {
                println!("{:4} {s}: {}", names.len(), names[0]);
            }
        }
        "import" => {
            let bytes = read(&a[1]);
            let mut m = import(&Contents::read(&bytes).expect("map_data.esf"), "map");
            ok = compare(&m, &bytes);
            if let Some(ppd) = a.get(2) {
                let levels = Pathfinding::read(&read(ppd)).expect("pathfinding.ppd").restrictions;
                paint_restrictions(&mut m, &levels).expect("restrictions");
                let again = restrictions(&Ground::new(&m).expect("ground"));
                let place = |&(h, mask): &(usize, u8)| ((h % m.width as usize) as u16, (h / m.width as usize) as u16, mask);
                let same = again.iter().map(|l| l.iter().map(place).collect::<Vec<_>>()).eq(levels.iter().cloned());
                println!("{} restriction levels, built again the same: {same}", levels.len());
                ok &= same;
            }
            if let Some(ptd) = a.get(3) {
                let reference = decode_ptd(&read(ptd)).expect("trade_routes.ptd");
                let t = Instant::now();
                let missed = paint_trade_routes(&mut m, &reference).expect("trade routes");
                let took = t.elapsed();
                let built = trade_curves::build(&m).expect("build");
                let (same, backwards, other) = stretches(&built, &reference);
                println!(
                    "trade routes painted in {took:.2?}, {missed} stretches by the nearest hexes; built again {} of {}: {same} the same, \
                     {backwards} from their other end, {other} otherwise",
                    built.segments.len(),
                    reference.segments.len()
                );
                for i in 0..2 {
                    let pairs = |p: &Ptd| {
                        p.tables[i].iter().filter(|r| !r.refs.is_empty()).map(|r| (r.a, r.b)).collect::<std::collections::BTreeSet<_>>()
                    };
                    let (x, y) = (pairs(&built), pairs(&reference));
                    println!("  table {i}: {} pairs joined, the game's {}, {} in both", x.len(), y.len(), x.intersection(&y).count());
                    ok &= y.is_subset(&x);
                }
            }
            if let Some(source) = a.get(4) {
                against(&m, &MapHex::read(&read(source)).expect("map.hex"));
            }
        }
        "esf" => {
            for p in &a[1..] {
                let bytes = read(p);
                let out = encoded(&bytes);
                let at = out.iter().zip(&bytes).position(|(a, b)| a != b);
                println!("{p}: same {}, {} / {}, first at {at:?}", out == bytes, out.len(), bytes.len());
                ok &= out == bytes;
            }
        }
        other => panic!("{other}?"),
    }
    std::process::exit(i32::from(!ok));
}

/// A file as RPFM writes it.
fn encoded(bytes: &[u8]) -> Vec<u8> {
    let mut e = ESF::decode(&mut std::io::Cursor::new(bytes), &None).expect("esf");
    let mut out = std::io::Cursor::new(Vec::new());
    e.encode(&mut out, &None).expect("encode");
    out.into_inner()
}

/// What an imported map differs in from its real source.
fn against(m: &MapHex, s: &MapHex) {
    println!(
        "regions {} + {} (source {} + {}), ground types {} + {} (source {} + {})",
        m.land_regions.len(),
        m.sea_regions.len(),
        s.land_regions.len(),
        s.sea_regions.len(),
        m.land_grounds.len(),
        m.sea_grounds.len(),
        s.land_grounds.len(),
        s.sea_grounds.len()
    );
    let count = |f: &dyn Fn(&wce_terrain_io::attila::map_source::map_hex::Cell) -> u32| {
        m.cells.iter().zip(&s.cells).filter(|(a, b)| f(a) != f(b)).count()
    };
    println!(
        "cells that differ: terrain {}, region {}, passable {}, slot {}, sprawl {}, roads {}, bridge {}, rivers {}, trade {}, ground {}, \
         climate {}, attrition {}, restriction {}, borders {}",
        count(&|c| c.terrain() as u32),
        count(&|c| c.region().unwrap_or(9999)),
        count(&|c| c.is_passable().into()),
        count(&|c| c.slot().map_or(99, u32::from)),
        count(&|c| c.is_sprawl().into()),
        count(&|c| c.roads().into()),
        count(&|c| c.is_bridge().into()),
        count(&|c| c.rivers().into()),
        count(&|c| c.trade_routes().into()),
        count(&|c| c.ground().map_or(999, u32::from)),
        count(&|c| c.climate().map_or(999, u32::from)),
        count(&|c| c.attrition().map_or(999, u32::from)),
        count(&|c| c.restriction().into()),
        count(&|c| c.borders().into()),
    );
}

fn compare(m: &MapHex, reference: &[u8]) -> bool {
    let c = Contents::read(reference).expect("map_data.esf");
    let t = Instant::now();
    let model = MapModel::new(m, c.theatre.max_x, &c.earlier()).expect("model");
    let modelled = t.elapsed();
    let built = model.build(&c.theatre, c.date).expect("build");
    println!("{} x {}: model {modelled:.2?}, all {:.2?}", m.width, m.height, t.elapsed());
    // RPFM pads other sizes than the game past an array as big as the game's 1 MB buffer (PLAN.md, "Fixes to port to rpfm_lib"), so the
    // reference goes through its encoder too.
    let reference = encoded(reference);
    if built == reference {
        println!("the same {} bytes", built.len());
        return true;
    }

    let at = built.iter().zip(&reference).position(|(a, b)| a != b);
    println!("DIFFERENT: {} bytes, reference {}, first at {at:?}", built.len(), reference.len());
    let decode = |b: &[u8]| ESF::decode(&mut std::io::Cursor::new(b), &None).expect("esf");
    let mut left = 12;
    nodes("", decode(&built).root_node(), decode(&reference).root_node(), &mut left);
    false
}

fn nodes(path: &str, a: &NodeType, b: &NodeType, left: &mut usize) {
    if a == b || *left == 0 {
        return;
    }

    if let (NodeType::Record(x), NodeType::Record(y)) = (a, b)
        && x.name() == y.name()
        && x.children().len() == y.children().len()
        && x.children().iter().zip(y.children()).all(|(a, b)| a.len() == b.len())
    {
        if x.record_flags() != y.record_flags() || x.version() != y.version() {
            println!("{path}/{}: flags {:?} v{} / {:?} v{}", x.name(), x.record_flags(), x.version(), y.record_flags(), y.version());
            *left -= 1;
        }
        for (g, (p, q)) in x.children().iter().zip(y.children()).enumerate() {
            let name = p.first().and_then(|n| if let NodeType::Ascii(t) = n { Some(t.as_str()) } else { None }).unwrap_or("");
            for (i, (p, q)) in p.iter().zip(q).enumerate() {
                nodes(&format!("{path}/{}[{g} {name}]{i}", x.name()), p, q, left);
            }
        }
        return;
    }

    *left -= 1;
    let short = |n: &NodeType| match n {
        NodeType::Record(r) => format!("{} of {:?} nodes", r.name(), r.children().iter().map(Vec::len).take(12).collect::<Vec<_>>()),
        n => format!("{n:?}").chars().take(160).collect(),
    };
    println!("{path}: {} / {}", short(a), short(b));
}

/// The costs in an Assembly Kit's tables.
fn costs(folder: &str, campaign: &str) -> Costs {
    let rows = |table: &str| -> Vec<std::collections::HashMap<String, String>> {
        let text = std::fs::read_to_string(format!("{folder}/{table}.xml")).unwrap_or_else(|e| panic!("{table}: {e}"));
        text.split(&format!("<{table} "))
            .skip(1)
            .map(|row| {
                let field = |l: &str| {
                    l.trim().strip_prefix('<')?.split_once('>').map(|(k, v)| (k.to_owned(), v.split('<').next().unwrap_or("").to_owned()))
                };
                row.lines().skip(1).filter_map(field).collect()
            })
            .collect()
    };
    let cost = |r: &std::collections::HashMap<String, String>| r["movement_cost"].parse().expect("movement_cost");
    Costs {
        grounds: rows("campaign_ground_types").iter().map(|r| (r["type"].clone(), cost(r))).collect(),
        best_road: rows("campaign_map_roads").iter().rfind(|r| r["campaign"] == campaign).map(cost),
        first_road: rows("campaign_map_roads").iter().find(|r| r["campaign"] == campaign).map(cost),
    }
}

/// A `pathfinding.ppd` cut into its sections, the bridges sorted.
fn ppd_sections(b: &[u8]) -> Vec<(&'static str, Vec<Vec<u8>>)> {
    let mut at = 0;
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
    let u32_at = |at: usize| u16_at(at) | u16_at(at + 2) << 16;
    let mut out = Vec::new();
    let mut take = |name: &'static str, lens: Vec<usize>| {
        let items: Vec<Vec<u8>> = lens.iter().map(|&n| (b[at..at + n].to_vec(), at += n).0).collect();
        out.push((name, items));
        at
    };
    let regions = u32_at(12);
    let mut len = 16;
    for _ in 0..regions {
        len += 4 + u32_at(len);
    }
    let p = take("names", vec![len, 4]);
    let hexes = u16_at(p - 4) * u16_at(p - 2);
    let p = take("hexes", vec![8; hexes]);
    let p = take("cost table", vec![4 + 2 * u32_at(p)]);
    let groups = u16_at(p);
    let p = take("tile groups", vec![2 + 4 * groups]);
    let mut q = p;
    let mut list = |head: usize, count: usize, wide: usize, size: usize| {
        let mut n = head;
        for _ in 0..count {
            n += if wide == 2 { 2 + size * u16_at(q + n) } else { 4 + size * u32_at(q + n) };
        }
        q += n;
        n
    };
    let lens = (0..regions).map(|_| list(0, 1, 2, 5)).collect();
    let p = take("region entries", lens);
    list(2, 0, 2, 0);
    let mut lens = vec![2];
    lens.extend((0..u16_at(p)).map(|_| list(4, 2, 2, 5)));
    let p = take("beaches", lens);
    let p = take("coasts", vec![2 + 4 * u16_at(p)]);
    q = p + 2;
    let mut list = |head: usize, count: usize, size: usize| {
        let mut n = head;
        for _ in 0..count {
            n += 2 + size * u16_at(q + n);
        }
        q += n;
        n
    };
    let mut lens = vec![2];
    lens.extend((0..u16_at(p)).map(|_| list(0, 2, 4)));
    take("bridges", lens);
    let p = take("distances", vec![4; groups * groups]);
    let p = take("rims", vec![4 + 4 * u32_at(p), 4 * groups]);
    q = p + 2;
    let mut lens = vec![2];
    lens.extend((0..u16_at(p)).map(|_| {
        let head = 4 + 4 * u32_at(q);
        let n = head + 2 + 5 * u16_at(q + head);
        q += n;
        n
    }));
    let p = take("roads", lens);
    q = p + 1;
    let mut lens = vec![1];
    lens.extend((0..b[p]).map(|_| {
        let n = 4 + 5 * u32_at(q);
        q += n;
        n
    }));
    let p = take("restrictions", lens);
    assert_eq!(p + 4, b.len(), "bytes left");
    out[7].1[1..].sort();
    out
}

fn compare_ppd(m: &MapHex, reference: &[u8], costs: &Costs) -> bool {
    let t = Instant::now();
    let built = pathfinding::build(m, costs).expect("build");
    println!("{} x {}: {:.2?}, {} bytes, reference {}", m.width, m.height, t.elapsed(), built.len(), reference.len());
    let mut ok = built.len() == reference.len();
    for ((name, a), (_, b)) in ppd_sections(&built).iter().zip(&ppd_sections(reference)) {
        let differ = a.iter().zip(b).filter(|(a, b)| a != b).count();
        if a.len() == b.len() && differ == 0 {
            println!("{name}: the same {}", a.len());
            continue;
        }

        ok = false;
        println!("{name}: DIFFERENT, {} / {}, {differ} differ", a.len(), b.len());
        for (i, (a, b)) in a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b).take(3) {
            println!("  {i}: {:?} / {:?}", &a[..a.len().min(24)], &b[..b.len().min(24)]);
        }
    }
    ok
}

/// How many of the game's stretches of trade route are the same, how many fitted from their other end, and how many neither.
fn stretches(built: &Ptd, game: &Ptd) -> (usize, usize, usize) {
    let end = |c: &[i32]| (c[0], c[1]);
    let ends = |s: &PtdSegment| {
        let (a, b) = (end(&s.curves[0]), end(&s.curves[s.curves.len() - 1][6..]));
        (a.min(b), a.max(b))
    };
    let by_ends: std::collections::HashMap<_, _> = built.segments.iter().map(|s| (ends(s), s)).collect();
    let (mut same, mut backwards, mut other) = (0, 0, 0);
    for s in &game.segments {
        *match by_ends.get(&ends(s)) {
            Some(x) if x.curves == s.curves => &mut same,
            Some(x) if x.curves[0][..2] != s.curves[0][..2] => &mut backwards,
            _ => &mut other,
        } += 1;
    }
    (same, backwards, other)
}

/// The game's lines, one by one, among the built ones.
fn compare_pbd(built: &Pbd, game: &Pbd) -> bool {
    type Lines<'a> = std::collections::BTreeMap<(u32, u32), &'a Vec<Vec<(u16, u16)>>>;
    fn of(p: &Pbd) -> Lines<'_> {
        p.entries.iter().flat_map(|e| e.segments.iter().map(move |s| ((e.region, s.neighbour), &s.lines))).collect()
    }
    let (x, y) = (of(built), of(game));
    let missing = y.keys().filter(|k| !x.contains_key(k)).count();
    let lines = y.values().map(|l| l.len()).sum::<usize>();
    let same = y.iter().filter_map(|(k, l)| Some(l.iter().filter(|l| x.get(k).is_some_and(|o| o.contains(l))).count())).sum::<usize>();
    println!("{} pairs of regions, the game's {} ({missing} of them not built); {same} lines of {lines} the same", x.len(), y.len());
    built.keys == game.keys && missing == 0 && same * 50 >= lines * 49
}

/// A map of the game opened and its files made again: the same ones with nothing changed; with a hex of land given to the neighbouring
/// region, files that read back as the changed map.
fn mount(game: &str) -> CampaignSource {
    let profile = GameProfile::from_env().clone();
    let mut config = Config::new(game, profile.clone());
    config.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = std::sync::Arc::new(Vfs::mount(&config).expect("vfs"));
    CampaignSource::open(vfs, &profile, Some(game.into())).expect("source")
}

/// The AI's ways, `hlp_data.esf`: kept whole for the map as it is, and how near the game's own are those made anew.
fn compare_ways(game: &str, campaign: &str, map: &str) -> bool {
    let source = mount(game);
    let m = GameMap::open(&source, map, campaign).expect("open");
    let shipped = source.map_file(map, HLP_DATA).expect("file");
    let ways = Ways::read(&shipped).expect("read");
    let model = m.model(&m.hex).expect("model");
    let written = ways.write().expect("write") == shipped;
    let t = Instant::now();
    let kept = ai_ways::rebuild(&shipped, &model, &model, &m.costs).expect("rebuild") == shipped;
    println!("read and written the same {written}; with nothing changed the same {kept}, in {:.2?}", t.elapsed());
    let t = Instant::now();
    let anew = ways.made_anew(&model, &m.costs).expect("made anew");
    println!("made anew in {:.2?}", t.elapsed());

    let all = |w: &Ways| w.regions.iter().flatten().map(|n| (n.area, n.clone())).collect::<BTreeMap<_, _>>();
    let (theirs, ours) = (all(&ways), all(&anew));
    let same = |f: &dyn Fn(&Node, &Node) -> bool| theirs.iter().filter(|(a, n)| ours.get(a).is_some_and(|o| f(n, o))).count();
    let beside = |n: &Node| n.crossings.iter().map(|c| c.area).collect::<std::collections::BTreeSet<_>>();
    println!(
        "nodes: {} and {}; as many: the place {}, the body {}, the areas beside {}, the crossings {}",
        theirs.len(),
        ours.len(),
        same(&|n, o| n.at == o.at),
        same(&|n, o| n.body == o.body),
        same(&|n, o| beside(n) == beside(o)),
        same(&|n, o| n.crossings.len() == o.crossings.len())
    );

    let (mut there, mut near, mut cost, mut port, mut count) = (0, 0, 0, 0, 0);
    let (mut ways_same, mut ways_near, mut ways_count) = (0, 0, 0);
    let apart =
        |a: (u16, u16), b: (u16, u16)| model.grid.distance(model.grid.at(a.0.into(), a.1.into()), model.grid.at(b.0.into(), b.1.into()));
    let close = |a: u32, b: u32| a.abs_diff(b) <= b / 10;
    for (area, n) in &theirs {
        let Some(o) = ours.get(area) else { continue };
        let twin = |c: &Crossing| o.crossings.iter().find(|d| (d.area, d.from, d.to) == (c.area, c.from, c.to));
        for c in &n.crossings {
            count += 1;
            near += usize::from(o.crossings.iter().any(|d| d.area == c.area && apart(c.from, d.from) < 5));
            let Some(d) = twin(c) else { continue };
            there += 1;
            cost += usize::from(c.cost == d.cost);
            port += usize::from((c.land_sea, c.port) == (d.land_sea, d.port));
            for e in n.crossings.iter().filter(|e| e.place != c.place) {
                let Some(f) = twin(e) else { continue };
                let of = |n: &Node, i: u8, j: u8| n.costs[usize::from(i) * (n.crossings.len() - 1) + usize::from(j) - usize::from(i < j)];
                let (x, y) = (of(n, c.place, e.place), of(o, d.place, f.place));
                ways_count += 1;
                ways_same += usize::from(x == y);
                ways_near += usize::from(close(x, y));
                if x != y && std::env::var("SHOW").is_ok() {
                    println!("  {area} {:?} to {:?}: {x}, made {y}", c.from, e.from);
                }
            }
        }
    }
    println!("crossings: {count}; made the same {there} (cost {cost}, kind {port}), or within 5 hexes {near}");
    println!("ways between the same crossings: {ways_count}; the same cost {ways_same}, within a tenth {ways_near}");
    let made: usize = ours.values().map(|n| n.crossings.len()).sum();
    println!("crossings made: {made}");
    written && kept
}

fn compare_files(game: &str, campaign: &str, map: &str) -> bool {
    let source = mount(game);
    let t = Instant::now();
    let m = GameMap::open(&source, map, campaign).expect("open");
    println!("opened in {:.2?}", t.elapsed());

    let shipped = |f: &str| source.map_file(map, f).expect("file");
    let routes = decode_ptd(&shipped("trade_routes.ptd")).expect("ptd");
    let again = trade_curves::rebuild(&routes, &m.hex, &m.hex).expect("trade routes");
    let (same, backwards, other) = stretches(&again, &routes);
    println!("trade routes with nothing changed: {same} stretches the same, {backwards} from their other end, {other} otherwise");
    let borders = decode_pbd(&shipped("display/borders/borders.pbd")).expect("pbd");
    let mut ok = borders.encode() == shipped("display/borders/borders.pbd");
    ok &= border_lines::rebuild(&borders, &m.hex, &m.hex).expect("borders").encode() == borders.encode();
    println!("borders with nothing changed: the same {ok}");
    ok &= backwards == 0 && m.files(&m.hex).expect("files").is_empty();

    let mut after = MapHex::clone(&m.hex);
    let grid = Grid { width: after.width, height: after.height };
    let plain = |h: usize| after.cells[h].is_plain_land() && after.cells[h].slot().is_none() && !after.cells[h].is_sprawl();
    let (h, to) = (0..after.cells.len())
        .filter(|&h| plain(h) && after.cells[h].roads() == 0)
        .find_map(|h| {
            let n = grid.around(h).into_iter().flatten().find(|&n| plain(n) && after.cells[n].region() != after.cells[h].region())?;
            Some((h, after.cells[n].region()))
        })
        .expect("a border");
    after.cells[h].set_region(to);
    after.update_borders();
    let t = Instant::now();
    let files = m.files(&after).expect("files");
    println!("the hex {h} given to another region: {} files in {:.2?}", files.len(), t.elapsed());
    for (path, bytes) in &files {
        let old = source.read(path).expect("shipped");
        let differ = old.iter().zip(bytes).filter(|(a, b)| a != b).count() + old.len().abs_diff(bytes.len());
        println!("  {path}: {} bytes, the game's {}, {differ} differ", bytes.len(), old.len());
    }
    let at = |f: &str| &files.iter().find(|(p, _)| p.ends_with(f)).expect("file").1;
    ok &= Contents::read(at("map_data.esf")).expect("map_data.esf").hexes[h].region == to.expect("region") as usize;
    let (old, new) = (Ways::read(&shipped(HLP_DATA)).expect("ways"), Ways::read(at(HLP_DATA)).expect("ways"));
    let same = old.regions.iter().zip(&new.regions).filter(|(a, b)| a == b).count();
    println!("the AI's ways of {same} of {} regions are as they were", old.regions.len());
    ok &= same + 40 > old.regions.len();
    ok &= Pathfinding::read(at("pathfinding.ppd")).is_ok() && decode_ptd(at("trade_routes.ptd")).is_ok_and(|p| p.crc_ok);
    ok && decode_pbd(at("borders.pbd")).is_ok_and(|p| p.crc_ok)
}

/// Every town, port and slot of a map moved to places around it where it says it fits: what is refused all the same, and why.
fn moves(m: &MapHex) -> bool {
    use wce_terrain_io::attila::map_source::edits::{Part, handle, move_part, town};
    const NEAR: [(i64, i64); 6] = [(3, 1), (-4, 2), (6, -5), (-8, -7), (12, 3), (0, 15)];
    let names: Vec<String> = m.land_regions.clone();
    let results: Vec<(String, String)> = names
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, name)| {
            let t = town(m, i as u32);
            let parts = t.iter().flat_map(|t| [Part::Town, Part::Port].into_iter().chain((0..t.slots.len() - 1).map(Part::Slot)));
            let mut out = vec![];
            for part in parts.collect::<Vec<_>>() {
                let Some(at) = t.as_ref().and_then(|t| handle(t, part)) else { continue };
                for (dc, dr) in NEAR {
                    let (w, h) = (i64::from(m.width), i64::from(m.height));
                    let (c, r) = (at as i64 % w + dc, at as i64 / w + dr);
                    if c < 0 || r < 0 || c >= w || r >= h {
                        continue;
                    }
                    let to = (r * w + c) as usize;
                    let mut after = m.clone();
                    let said = match move_part(&mut after, name, part, to, false) {
                        Ok(said) => {
                            let there = town(&after, i as u32).and_then(|t| handle(&t, part)) == Some(to);
                            if there { said.unwrap_or_else(|| "moved".to_owned()) } else { "MOVED ELSEWHERE".to_owned() }
                        }
                        Err(why) => why,
                    };
                    let kind = match part {
                        Part::Slot(_) => "slot".to_owned(),
                        p => format!("{p:?}").to_lowercase(),
                    };
                    out.push((
                        format!("{kind}: {}", said.replace(|c: char| c.is_ascii_digit(), "n")),
                        format!("{name} {part:?} to {c}, {r}"),
                    ));
                }
            }
            out
        })
        .collect();
    let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    results.into_iter().for_each(|(k, v)| by.entry(k).or_default().push(v));
    for (k, v) in &by {
        println!("{:5} {k} ({})", v.len(), v[0]);
    }
    !by.keys().any(|k| k.contains("ELSEWHERE"))
}
