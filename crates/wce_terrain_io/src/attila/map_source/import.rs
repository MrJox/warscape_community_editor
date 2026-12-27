//! A `map.hex` from a `map_data.esf`, for the maps whose source was never released. It keeps everything but the trade routes and the
//! restriction levels, which are left empty here ([`super::map_hex::Cell::set_trade_routes`]: `trade_routes.ptd` and `pathfinding.ppd`
//! have them). Which regions and ground types are sea, and what an impassable hex would be, are worked out: whatever the answer, the map
//! builds the same `map_data.esf`.
//!
//! Ported from CAIME's `MapDataImporter` (see THIRD_PARTY.md).

use super::areas::AreaKind;
use super::grid::Grid;
use super::map_data::{Contents, HexInfo, RegionInfo};
use super::map_hex::{ATTILA_VERSION, Cell, MAIN_SLOT, MapHex, PORT_SLOT, Terrain};

/// The source of a map, `map` its folder's name.
#[must_use]
pub fn import(c: &Contents, map: &str) -> MapHex {
    let grid = Grid { width: c.width, height: c.height };
    let land_grounds = land_ground_count(c, grid);
    let sea_ground = |g: Option<u8>| g.is_some_and(|g| usize::from(g) >= land_grounds);

    // The land regions run up to the last with a settlement, or with land ground and no sea flag.
    let mut land_ground = vec![false; c.regions.len()];
    c.hexes.iter().filter(|h| !sea_ground(h.ground)).for_each(|h| land_ground[h.region] = true);
    let is_land = |(i, r): &(usize, &RegionInfo)| !r.slots.is_empty() || land_ground[*i] && !r.sea;
    let land_regions = c.regions.iter().enumerate().filter(is_land).map(|(i, _)| i + 1).max().unwrap_or(0);

    let mut cells: Vec<Cell> = c
        .hexes
        .iter()
        .map(|h| {
            let mut cell = Cell::default();
            cell.set_region(Some(h.region as u32));
            cell.set_ground(h.ground);
            cell.set_climate(h.climate);
            cell.set_attrition(h.attrition);
            cell.set_roads(h.roads);
            cell.set_rivers(h.rivers);
            cell.set_passable(h.kind != AreaKind::Impassable);
            cell.set_bridge(h.kind == AreaKind::Bridge);
            cell.set_terrain(match h.kind {
                AreaKind::Sea | AreaKind::Bridge => Terrain::Sea,
                AreaKind::Beach => Terrain::Beach,
                AreaKind::Cliff | AreaKind::BridgeCliff => Terrain::Cliff,
                AreaKind::Impassable if sea_ground(h.ground) => Terrain::Sea,
                AreaKind::Land | AreaKind::Impassable => Terrain::Land,
            });
            cell
        })
        .collect();

    // An impassable land hex on the coast is a beach by a beach, a cliff elsewhere, as on the game's own maps.
    let coast: Vec<(usize, Terrain)> = (0..cells.len())
        .filter(|&h| !cells[h].is_passable() && !cells[h].is_sea())
        .filter(|&h| grid.neighbours(h).into_iter().flatten().any(|n| cells[n].is_sea()))
        .map(|h| {
            let beach = grid.neighbours(h).into_iter().flatten().any(|n| c.hexes[n].kind == AreaKind::Beach);
            (h, if beach { Terrain::Beach } else { Terrain::Cliff })
        })
        .collect();
    coast.into_iter().for_each(|(h, t)| cells[h].set_terrain(t));

    for r in &c.regions {
        r.footprint.iter().for_each(|&h| cells[h].set_sprawl(true));
        let own = if r.is_stacked() { 1 } else { r.slots.len() };
        let others = r.slots.iter().take(own).skip(1).enumerate().map(|(i, s)| (PORT_SLOT + 1 + i as u8, s));
        let main = r.slots.first().map(|s| (MAIN_SLOT, s));
        for (slot, hexes) in std::iter::once((PORT_SLOT, &r.port)).chain(main).chain(others) {
            for &h in hexes {
                cells[h].set_slot(Some(slot));
                cells[h].set_sprawl(true);
            }
        }
    }

    let mut m = MapHex {
        major: 0,
        minor: ATTILA_VERSION,
        game: "attila".to_owned(),
        map: map.to_owned(),
        land_regions: c.regions[..land_regions].iter().map(|r| r.name.clone()).collect(),
        sea_regions: c.regions[land_regions..].iter().map(|r| r.name.clone()).collect(),
        land_grounds: c.grounds[..land_grounds].to_vec(),
        sea_grounds: c.grounds[land_grounds..].to_vec(),
        climates: c.climates.clone(),
        attritions: c.attritions.clone(),
        land_colours: c.regions[..land_regions].iter().map(|r| r.colour).collect(),
        sea_colours: c.regions[land_regions..].iter().map(|r| r.colour).collect(),
        width: c.width,
        height: c.height,
        cells,
    };
    m.update_borders();
    m
}

/// How many of the ground types are land's: between the last under passable land and the first under passable sea, where the cliffs are
/// explained best (a passable land hex is a cliff when it touches sea, impassable sea too).
fn land_ground_count(c: &Contents, grid: Grid) -> usize {
    let (mut lowest, mut highest) = (0, c.grounds.len());
    for h in &c.hexes {
        match h.ground.map(usize::from) {
            Some(g) if h.kind.is_sea() => highest = highest.min(g),
            Some(g) if h.kind != AreaKind::Impassable => lowest = lowest.max(g + 1),
            _ => {}
        }
    }
    let wrong = |split: usize| {
        let sea = |n: usize| {
            let n = &c.hexes[n];
            n.kind.is_sea() || n.kind == AreaKind::Impassable && n.ground.is_some_and(|g| usize::from(g) >= split)
        };
        let checked = |h: &(usize, &HexInfo)| matches!(h.1.kind, AreaKind::Land | AreaKind::Cliff | AreaKind::BridgeCliff);
        c.hexes
            .iter()
            .enumerate()
            .filter(checked)
            .filter(|(h, i)| grid.neighbours(*h).into_iter().flatten().any(sea) != (i.kind != AreaKind::Land))
            .count()
    };
    if lowest >= highest { highest } else { (lowest..=highest).rev().min_by_key(|&s| wrong(s)).unwrap_or(highest) }
}
