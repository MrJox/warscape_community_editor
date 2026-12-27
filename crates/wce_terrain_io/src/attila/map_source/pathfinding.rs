//! `pathfinding.ppd`, what armies and fleets move by on the campaign map, built from a [`MapHex`]: byte for byte the game's own, but for
//! a bridge's place in their list on `main_attila_map` (nothing goes by it). The layout is in [`super::super::pathfinding`], which reads
//! the file.
//!
//! Ported from CAIME's `PathfindingExporter` (see THIRD_PARTY.md); the order of the region entries and of the bridges is the game's, found
//! by comparing.

use wce_formats::bytes::crc32;

use super::super::pathfinding::{MAGIC, Road};
use super::connectivity::{Bodies, Bridges, EdgeList, TileGroups, beaches, flood_order, region_entries, restrictions};
use super::ground::Ground;
use super::map_hex::MapHex;
use super::movement_costs::{Costs, distances, edge_costs};
use super::road_segments::road_segments;

/// The version with the restriction levels, which Attila's maps have.
const VERSION: u32 = 2;

struct Writer(Vec<u8>);

impl Writer {
    fn u16(&mut self, v: usize, what: &str) -> Result<(), String> {
        let v = u16::try_from(v).map_err(|_| format!("the map has {v} {what}, and pathfinding.ppd holds up to 65535"))?;
        self.0.extend(v.to_le_bytes());
        Ok(())
    }

    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }

    fn hex(&mut self, g: &Ground, h: usize) {
        self.0.extend((g.grid.column(h) as u16).to_le_bytes());
        self.0.extend((g.grid.row(h) as u16).to_le_bytes());
    }

    fn edges(&mut self, g: &Ground, list: &EdgeList) {
        for &(h, mask) in list {
            self.hex(g, h);
            self.0.push(mask);
        }
    }

    fn road(&mut self, r: &Road) -> Result<(), String> {
        self.u32(r.pairs.len() as u32);
        for (a, b) in &r.pairs {
            self.0.extend(a.to_le_bytes());
            self.0.extend(b.to_le_bytes());
        }
        self.u16(r.edges.len(), "hexes in a road segment")?;
        for (c, row, mask) in &r.edges {
            self.0.extend(c.to_le_bytes());
            self.0.extend(row.to_le_bytes());
            self.0.push(*mask);
        }
        Ok(())
    }
}

/// The `pathfinding.ppd` of a map.
///
/// # Errors
///
/// The map can't be built from as it is, or has more of something than the file holds.
pub fn build(hex: &MapHex, costs: &Costs) -> Result<Vec<u8>, String> {
    let g = &Ground::new(hex)?;
    let order = flood_order(g);
    let bridges = Bridges::new(g, &order)?;
    let bodies = Bodies::new(g, &bridges)?;
    let groups = TileGroups::new(g, &bodies)?;
    let rims = groups.rims(g);
    let ((edges, distances), roads) =
        rayon::join(|| rayon::join(|| edge_costs(g, costs), || distances(g, costs, &bridges, &groups, &rims)), || road_segments(g));
    let (edges, distances) = (edges?, distances?);

    let mut w = Writer(Vec::with_capacity(g.count() * 8 + distances.len() * 4 + (1 << 20)));
    w.0.extend(MAGIC);
    w.u32(VERSION);
    w.u32(hex.land_regions.len() as u32);
    for r in &hex.land_regions {
        w.u32(r.len() as u32);
        w.0.extend(r.as_bytes());
    }
    w.u16(hex.width as usize, "columns")?;
    w.u16(hex.height as usize, "rows")?;

    // A hex: its edges, its tile group's 12 bits, its kind.
    for (h, e) in edges.edges.iter().enumerate() {
        w.0.extend(e);
        w.0.extend((groups.of_hex[h] | (g.kind(h) as u16) << 12).to_le_bytes());
    }
    w.u32(edges.table.len() as u32);
    edges.table.iter().for_each(|c| w.0.extend(c.to_le_bytes()));
    w.u16(groups.groups.len(), "tile groups")?;
    for &(body, region) in &groups.groups {
        w.u16(usize::from(body), "")?;
        w.u16(region as usize + 1, "regions")?;
    }
    for list in region_entries(g, &order) {
        w.u16(list.len(), "hexes along a region's border")?;
        w.edges(g, &list);
    }

    let beaches = beaches(g, &bodies);
    w.u16(beaches.len(), "beaches")?;
    for b in &beaches {
        w.u16(usize::from(b.land), "")?;
        w.u16(usize::from(b.sea), "")?;
        for list in [&b.boarding, &b.landing] {
            w.u16(list.len(), "hexes along a coast")?;
            w.edges(g, list);
        }
    }
    w.u16(bodies.pairs.len(), "coasts")?;
    for &(a, b) in &bodies.pairs {
        w.u16(usize::from(a.min(b)), "")?;
        w.u16(usize::from(a.max(b)), "")?;
    }

    w.u16(bridges.bridges.len(), "bridges")?;
    for side in bridges.bridges.iter().flatten() {
        w.u16(side.len(), "hexes at a bridge's end")?;
        side.iter().for_each(|&h| w.hex(g, h));
    }
    distances.iter().for_each(|&d| w.u32(d));

    // The hexes one leaves each tile group from, and where each group's start among them.
    w.u32(rims.iter().map(Vec::len).sum::<usize>() as u32);
    rims.iter().flatten().for_each(|&h| w.hex(g, h));
    let mut before = 0;
    for r in &rims {
        w.u32(before);
        before += r.len() as u32;
    }

    w.u16(roads.len(), "road segments")?;
    roads.iter().try_for_each(|r| w.road(r))?;
    let restrictions = restrictions(g);
    w.0.push(restrictions.len() as u8);
    for list in &restrictions {
        w.u32(list.len() as u32);
        w.edges(g, list);
    }
    let crc = crc32(&w.0);
    w.u32(crc);
    Ok(w.0)
}
