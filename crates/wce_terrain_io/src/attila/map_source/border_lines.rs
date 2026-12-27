//! `borders.pbd`, the lines of hexes the campaign map's borders are drawn along, built from a [`MapHex`]. The layout is in
//! [`super::super::borders`], which reads the file.
//!
//! Ported from CAIME's `BordersExporter` (see THIRD_PARTY.md).

use std::collections::{BTreeMap, HashMap};

use super::super::borders::{Pbd, PbdEntry, PbdSegment};
use super::ground::{Ground, NONE};
use super::map_hex::MapHex;

/// The file's version.
const VERSION: (u16, u16) = (1, 0x12a);

/// A pair of regions' lines, the first's hexes.
type Lines = BTreeMap<(u32, u32), Vec<Vec<(u16, u16)>>>;

/// The `borders.pbd` of a map: the game's own, but for 1 line in 130, which it ends a hex earlier.
///
/// # Errors
///
/// A hex without a region.
pub fn build(hex: &MapHex) -> Result<Pbd, String> {
    let mut out = Pbd { version: VERSION, keys: hex.regions().cloned().collect(), entries: Vec::new(), crc: 0, crc_ok: true };
    lines(hex)?.into_iter().for_each(|(pair, lines)| set_lines(&mut out, pair, lines));
    Ok(out)
}

/// The `borders.pbd` of a map that was changed: the lines the change left alone stay as they are in the file, in their places.
///
/// # Errors
///
/// A hex without a region.
pub fn rebuild(file: &Pbd, before: &MapHex, after: &MapHex) -> Result<Pbd, String> {
    let (old, new) = rayon::join(|| lines(before), || lines(after));
    let (old, mut new) = (by_name(before, old?), by_name(after, new?));
    let mut out = file.clone();
    out.keys = after.regions().cloned().collect();
    let place: HashMap<&String, u32> = after.regions().enumerate().map(|(i, r)| (r, i as u32)).collect();
    let renumbered = |i: u32| file.keys.get(i as usize).and_then(|k| place.get(k)).copied();

    // The file's own pairs, those of regions that are gone left out.
    out.entries.clear();
    for e in &file.entries {
        let Some(region) = renumbered(e.region) else { continue };
        let mut segments = Vec::with_capacity(e.segments.len());
        for s in &e.segments {
            let Some(neighbour) = renumbered(s.neighbour) else { continue };
            let pair = (file.keys[e.region as usize].clone(), file.keys[s.neighbour as usize].clone());
            match new.remove(&pair) {
                Some(lines) if old.get(&pair) == Some(&lines) => segments.push(PbdSegment { neighbour, lines: s.lines.clone() }),
                Some(lines) => segments.push(PbdSegment { neighbour, lines }),
                None => {}
            }
        }
        if !segments.is_empty() {
            out.entries.push(PbdEntry { region, segments });
        }
    }

    // Then the new ones; a pair the file never had, with the change nowhere near, stays out.
    for (pair, lines) in new.into_iter().filter(|(pair, lines)| old.get(pair) != Some(lines)) {
        set_lines(&mut out, (place[&pair.0], place[&pair.1]), lines);
    }
    Ok(out)
}

fn by_name(hex: &MapHex, lines: Lines) -> BTreeMap<(String, String), Vec<Vec<(u16, u16)>>> {
    let names: Vec<&String> = hex.regions().collect();
    lines.into_iter().map(|((a, b), l)| ((names[a as usize].clone(), names[b as usize].clone()), l)).collect()
}

fn set_lines(out: &mut Pbd, (region, neighbour): (u32, u32), lines: Vec<Vec<(u16, u16)>>) {
    let segment = PbdSegment { neighbour, lines };
    match out.entries.iter_mut().find(|e| e.region == region) {
        Some(e) => e.segments.push(segment),
        None => out.entries.push(PbdEntry { region, segments: vec![segment] }),
    }
}

/// Every pair's lines, land with land and sea with sea, those of a single hex left out.
fn lines(hex: &MapHex) -> Result<Lines, String> {
    let g = &Ground::new(hex)?;
    let mut settled = vec![false; hex.region_count()];
    g.cells.iter().zip(&g.regions).filter(|(c, _)| c.is_sprawl()).for_each(|(_, &r)| settled[r as usize] = true);
    let kind = |r: u32| ((r as usize) < hex.land_regions.len()).then(|| settled[r as usize]);

    // The lines that start where three regions meet, or at the map's edge, then those that go round.
    let mut out = Lines::new();
    let mut walked = vec![0u8; g.count()];
    for whole in [false, true] {
        for h in 0..g.count() {
            for (d, n) in g.neighbours(h) {
                let (own, other) = (g.regions[h], g.regions[n]);
                if own == other || walked[h] >> d & 1 == 1 || !whole && within(g, h, (d + 5) % 6, own, other) {
                    continue;
                }

                let line = walk(g, h, d, other, &mut walked);
                if kind(own) == kind(other) && line.len() > 1 {
                    out.entry((own, other)).or_default().push(line);
                }
            }
        }
    }
    Ok(out)
}

/// Whether a hex's neighbour is of one of two regions.
fn within(g: &Ground, h: usize, d: usize, a: u32, b: u32) -> bool {
    let n = g.around[h][d];
    n != NONE && [a, b].contains(&g.regions[n as usize])
}

/// The hexes of a region along its border with another, clockwise round it from a hex and the edge to the other.
fn walk(g: &Ground, mut h: usize, mut d: usize, other: u32, walked: &mut [u8]) -> Vec<(u16, u16)> {
    let own = g.regions[h];
    let mut out = Vec::new();
    while walked[h] >> d & 1 == 0 {
        walked[h] |= 1 << d;
        let place = (g.grid.column(h) as u16, g.grid.row(h) as u16);
        if out.last() != Some(&place) {
            out.push(place);
        }

        // The hex at the edge's far corner: the other's, and the border turns round this one; the region's own, and it goes on there.
        let next = (d + 1) % 6;
        if !within(g, h, next, own, other) {
            break;
        }
        let n = g.around[h][next] as usize;
        if g.regions[n] == own {
            (h, d) = (n, (d + 5) % 6);
        } else {
            d = next;
        }
    }
    out
}
