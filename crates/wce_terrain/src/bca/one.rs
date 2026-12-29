//! One battle catchment area (BCA) by the generator's rules, for one made or changed by hand: the tile it goes on, and its deployment
//! zones, from the tiles around it alone (no need to make the map's 24,900 again).

use std::collections::HashSet;
use std::path::PathBuf;

use wce_formats::xml_doc::{XmlError, XmlSplice};
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::fill::Placement;
use wce_tile::battle_map::tile_db::TileDatabase;

use super::plan::same_zones;
use super::{Bca, Spec, cell_instances, deploy, in_list, load_masks, zones_xml};
use crate::terry::{EntityKind, TerryProject};

/// What the generator goes by: its spec and where the tiles' deployment masks are (kits' `raw_data`, in the data source order).
#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub spec: Spec,
    pub roots: Vec<PathBuf>,
}

/// The cells a battle's ground reaches from its centre.
const REACH: i32 = 4;

/// A map's placement as the tile database's; none when it doesn't know the tile.
pub fn known(db: &TileDatabase, p: &MapPlacement) -> Option<Placement> {
    let same = |a: &str, b: &str| {
        let norm = |c: char| if c == '/' { '\\' } else { c.to_ascii_lowercase() };
        let ends = |c| matches!(c, '/' | '\\');
        a.trim_matches(ends).chars().map(norm).eq(b.trim_matches(ends).chars().map(norm))
    };
    let (tile, t) = db.tiles.iter().enumerate().find(|(_, t)| same(&t.location, &p.location))?;
    let variation = t.variations.iter().position(|v| same(&v.location, &p.variation))?;
    Some(placement(p, tile, variation))
}

/// A placement of the database's tile and variation (their indices).
pub fn placement(p: &MapPlacement, tile: usize, variation: usize) -> Placement {
    Placement {
        tile,
        variation,
        x: p.x as i16,
        y: p.y as i16,
        flags: (p.rotation & 0xf0) | if p.flipped { 4 } else { 0 },
        climate: p.climate,
        lf: [0.0, 0.0],
    }
}

/// Where a BCA of a type goes for a cell: the centre the generator gives the tile there that makes the type (a settlement, a bridge, a
/// coast), with the tile's name; none: no tile there makes one.
pub fn on_tile(rules: &Rules, db: &TileDatabase, placed: &PlacedMap, kind: &str, cell: (i32, i32)) -> Option<((i32, i32), String)> {
    let t = rules.spec.types.iter().find(|t| t.name == kind)?;
    if t.infield.is_empty() {
        return None;
    }

    let here = placed.in_rect([cell.0, cell.1, cell.0 + 1, cell.1 + 1]).into_iter().filter_map(|i| known(db, &placed.placements[i]));
    let p = here.into_iter().find(|p| in_list(db, &t.infield, p))?;
    let tile = &db.tiles[p.tile];
    let name = tile.location.replace('\\', "/");
    let name = name.trim_matches('/').trim_start_matches("terrain/tiles/battle/").to_owned();
    Some(((i32::from(p.x) + tile.width / 2, i32::from(p.y) + tile.height / 2), name))
}

/// The BCA of a type centred on a corner of cells, as the generator would make it there: its zones, and in `errors` what is wrong.
///
/// # Errors
///
/// The spec has no such type.
pub fn make(rules: &Rules, db: &TileDatabase, placed: &PlacedMap, kind: &str, cell: (i32, i32)) -> Result<Bca, String> {
    let type_index = rules.spec.types.iter().position(|t| t.name == kind).ok_or_else(|| format!("the kit's spec has no type {kind}"))?;
    let mut b = Bca { name: String::new(), kind: kind.to_owned(), cell, type_index, instance: usize::MAX, errors: vec![], zones: vec![] };
    if let Some(dep) = rules.spec.types[type_index].deployment.as_ref().filter(|d| !d.category.is_empty()) {
        let near = placed.in_rect([cell.0 - REACH, cell.1 - REACH, cell.0 + REACH, cell.1 + REACH]);
        let instances: Vec<Placement> = near.into_iter().filter_map(|i| known(db, &placed.placements[i])).collect();
        let cells = cell_instances(db, placed.width, placed.height, &instances);
        let masks = load_masks(db, &instances, &rules.roots);
        deploy(&rules.spec, db, placed.width, placed.height, &instances, &cells, &masks, &mut b, dep);
    }

    Ok(b)
}

/// The zones of a project's BCA.
pub fn zones_of(p: &TerryProject, id: u64) -> Vec<u64> {
    let kids = p.entity(id).map_or(&[][..], |e| &e.children);
    kids.iter().copied().filter(|&k| p.entity(k).is_some_and(|z| matches!(p.kind(z), EntityKind::DeploymentZone))).collect()
}

/// Whether a BCA of the project has the zones of `b`.
pub fn same(p: &TerryProject, id: u64, b: &Bca, size: (u32, u32)) -> bool {
    let there: Vec<_> = zones_of(p, id).into_iter().filter_map(|z| p.entity(z)).collect();
    same_zones(p, &there, b, size)
}

/// A name no BCA of the project has: the first free number.
pub fn free_name(p: &TerryProject) -> String {
    let taken: HashSet<&str> = p.with_component("ECBattleCatchmentArea").map(|e| e.name.as_str()).collect();
    let mut n = taken.len();
    loop {
        let name = format!("BCA {n:05}");
        if !taken.contains(name.as_str()) {
            return name;
        }
        n += 1;
    }
}

/// Puts the zones of `b` in the place of those a BCA of the project has. The splices that did it (none: they are the same).
///
/// # Errors
///
/// The text can't be edited.
pub fn set_zones(
    p: &mut TerryProject,
    id: u64,
    b: &Bca,
    (w, h): (u32, u32),
    height: &dyn Fn(f64, f64) -> f64,
) -> Result<Vec<XmlSplice>, XmlError> {
    if same(p, id, b, (w, h)) {
        return Ok(vec![]);
    }

    let old = zones_of(p, id);
    let mut first = p.next_id();
    let mut out = if old.is_empty() { vec![] } else { p.remove_entities(&old)? };
    let mut take = || {
        first += 1;
        first - 1
    };
    let ids: Vec<(u64, Vec<u64>)> = b.zones.iter().map(|d| (take(), d.regions.iter().map(|_| take()).collect())).collect();
    if !ids.is_empty() {
        out.extend(p.insert_entities(&zones_xml(b, &ids, w, h, height))?);
        for (z, _) in &ids {
            out.extend(p.add_child(id, *z)?);
        }
    }

    Ok(out)
}
