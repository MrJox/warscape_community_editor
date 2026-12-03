//! Exploration: a campaign map's settlement slots by region (`map_data.esf`'s `REGION_DATA/SETTLEMENT_INFO`): each slot's positions
//! (hex cells), its area's cell count and centroid, the port's, for the regions whose key contains a text.
//!
//!   cargo run --release -p wce_terrain_io --example region_slots -- <map_data.esf> <text in the region's key>

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::{ESF, NodeType, RecordNode};

fn rec(n: &NodeType) -> Option<&RecordNode> {
    match n {
        NodeType::Record(r) => Some(r),
        _ => None,
    }
}

fn child<'a>(r: &'a RecordNode, name: &str) -> Option<&'a RecordNode> {
    r.children().iter().flatten().filter_map(rec).find(|c| c.name() == name)
}

/// Every group's first two u16 (a cell each).
fn cells(r: &RecordNode) -> Vec<(u16, u16)> {
    r.children()
        .iter()
        .filter_map(|g| {
            let mut v = g.iter().filter_map(|n| match n {
                NodeType::U16(x) => Some(*x),
                _ => None,
            });
            Some((v.next()?, v.next()?))
        })
        .collect()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let esf = ESF::decode(&mut Cursor::new(std::fs::read(&a[0]).expect("file")), &None).expect("esf");
    let root = rec(esf.root_node()).expect("root");
    let block = child(child(root, "REGIONS_DATA").expect("REGIONS_DATA"), "REGIONS_BLOCK").expect("REGIONS_BLOCK");
    for region in block.children().iter().flatten().filter_map(rec).filter(|r| r.name() == "REGION_DATA") {
        let key = region.children().first().and_then(|g| {
            g.iter().find_map(|n| match n {
                NodeType::Ascii(s) => Some(s.to_string()),
                _ => None,
            })
        });
        // `@x,y`: the regions whose world box (the record's two Coord2d) holds the point.
        let boxes: Vec<(f32, f32)> = region.children().first().map_or(vec![], |g| {
            g.iter()
                .filter_map(|n| match n {
                    NodeType::Coord2d(c) => Some((*c.x(), *c.y())),
                    _ => None,
                })
                .collect()
        });
        let hit = match a[1].strip_prefix('@').and_then(|p| p.split_once(',')) {
            Some((x, y)) => {
                let (x, y): (f32, f32) = (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
                boxes.len() >= 2 && x >= boxes[0].0 && x <= boxes[1].0 && y >= boxes[0].1 && y <= boxes[1].1
            }
            None => key.as_ref().is_some_and(|k| k.contains(&a[1])),
        };
        let Some(key) = key.filter(|_| hit) else { continue };
        println!("{boxes:?}");
        println!("{key}");
        let Some(info) = child(region, "SETTLEMENT_INFO") else { continue };
        let centroid = |c: &[(u16, u16)]| {
            let n = c.len().max(1) as f64;
            (c.iter().map(|p| f64::from(p.0)).sum::<f64>() / n, c.iter().map(|p| f64::from(p.1)).sum::<f64>() / n)
        };
        if let Some(slots) = child(info, "SLOT_ARRAY_BLOCK") {
            for (i, g) in slots.children().iter().enumerate() {
                let pos = g.iter().filter_map(rec).find(|r| r.name() == "SLOT_POSITIONS_BLOCK").map(cells).unwrap_or_default();
                let area = g.iter().filter_map(rec).find(|r| r.name() == "SLOT_AREA_BLOCK").map(cells).unwrap_or_default();
                let (cx, cy) = centroid(&area);
                let (lx, ly) = area.iter().fold((u16::MAX, u16::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
                let (hx, hy) = area.iter().fold((0, 0), |m, p| (m.0.max(p.0), m.1.max(p.1)));
                println!(
                    "  slot {i}: positions {pos:?} area {} cells, centroid ({cx:.1}, {cy:.1}), box ({lx},{ly})-({hx},{hy})",
                    area.len()
                );
            }
        }
        let port = child(info, "PORT_POSITIONS_BLOCK").map(cells).unwrap_or_default();
        let parea = child(info, "PORT_AREA_BLOCK").map(cells).unwrap_or_default();
        println!("  port: positions {port:?} area {} cells, centroid {:?}", parea.len(), centroid(&parea));
    }
}
