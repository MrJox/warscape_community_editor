//! A campaign map's painted tiles against its movement map (docs/plans/terrain_finish.md, Phase 2). Tiles are looks alone: where an army
//! walks, sails or follows a road is `map_data.esf`'s hex cells, so sea painted over a province is water one walks on. What the shipped
//! maps keep to, over `main_attila_map`'s and TDD's 1.1 million tiles (`movement_check`):
//!
//! - plain ground (not the large pieces: mountains, rivers) stands on hexes of land regions, or next to one (never farther);
//! - open sea stands on hexes of sea regions or next to one (69 of Attila's 32 002 do not);
//! - a coast tile has sea within two hexes, a road tile a road;
//! - a road has a road tile within two hexes but for gaps of up to 6 (Charlemagne's map has two longer ones).

use std::collections::HashMap;

use super::esf::MAP_DATA;
use super::roads::HexMap;
use super::start::CampaignSource;

/// The shortest road without road tiles told of: the shipped maps have dozens of up to 6 hexes.
const SHORTEST_BARE: usize = 8;

/// What a cell's tile set is to the movement map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Ground,
    Sea,
    Coast,
    Road,

    /// Nothing painted, or a set of large pieces that reach over the shore (the cliffs, mountains, rivers, lakes, wonders).
    Either,
}

impl Kind {
    /// Of a tile set by its name.
    pub fn of_set(name: &str) -> Self {
        match name {
            "sea" => Self::Sea,
            n if n.starts_with("sea_coast") => Self::Coast,
            n if n.starts_with("roads") => Self::Road,
            n if ["cliff", "mountains", "river", "lakes", "custom", "wonder", "dam"].iter().any(|k| n.contains(k)) => Self::Either,
            _ => Self::Ground,
        }
    }

    /// What it looks for, and within how many hexes.
    fn wants(self) -> Option<(Hex, i64)> {
        match self {
            Self::Ground => Some((Hex::Land, 1)),
            Self::Sea => Some((Hex::Sea, 1)),
            Self::Coast => Some((Hex::Sea, 2)),
            Self::Road => Some((Hex::Road, 2)),
            Self::Either => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hex {
    Land,
    Sea,
    Road,
}

/// Cells together whose tiles the movement map does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disagreement {
    pub kind: Kind,
    pub cells: usize,

    /// The first of them.
    pub at: (u32, u32),
}

/// A campaign map's movement as its hex cells tell it.
#[derive(Clone, Debug)]
pub struct Movement {
    hex: HexMap,

    /// Per region index, whether it is a sea region (none: the db does not know it).
    sea: Vec<Option<bool>>,
}

impl Movement {
    /// Of a map: its hex cells, the db's sea regions.
    ///
    /// # Errors
    ///
    /// The map has no `map_data.esf`, or it does not read.
    pub fn read(source: &CampaignSource, map: &str) -> Result<Self, String> {
        Ok(Self::new(HexMap::read(&source.map_file(map, MAP_DATA)?)?, source))
    }

    pub fn new(hex: HexMap, source: &CampaignSource) -> Self {
        let known: HashMap<String, bool> = source
            .rows("regions_tables")
            .into_iter()
            .filter_map(|r| Some((r.get("key")?.clone(), r.get("is_sea").is_some_and(|v| v == "true" || v == "1"))))
            .collect();
        let sea = hex.regions.iter().map(|r| known.get(r).copied()).collect();
        Self { hex, sea }
    }

    #[cfg(test)]
    pub(super) fn of(hex: HexMap, sea: Vec<Option<bool>>) -> Self {
        Self { hex, sea }
    }

    /// The hexes.
    #[must_use]
    pub fn hexes(&self) -> &HexMap {
        &self.hex
    }

    /// Whether a cell is in a sea region (none: the db does not know its region).
    #[must_use]
    pub fn sea(&self, cell: (u32, u32)) -> Option<bool> {
        self.sea.get(usize::from(self.hex.region(cell))).copied().flatten()
    }

    fn is(&self, cell: (u32, u32), what: Hex) -> bool {
        // A region the db does not know may be either.
        let sea = self.sea(cell);
        match what {
            Hex::Land => sea != Some(true),
            Hex::Sea => sea != Some(false),
            Hex::Road => self.hex.road(cell) != 0,
        }
    }

    /// The areas of a `w` x `h` tile map whose tiles the movement map does not have, the largest first (`kinds`: per cell, row by row).
    pub fn disagreements(&self, w: u32, h: u32, kinds: &[Kind]) -> Vec<Disagreement> {
        let g = self.hex.grid;
        let (sx, sy) = (g.world.0 / f64::from(w), g.world.1 / f64::from(h));
        let at = |c: usize| (c as u32 % w, c as u32 / w);
        let mut wrong: Vec<Option<Kind>> = kinds
            .iter()
            .enumerate()
            .map(|(c, &kind)| {
                let (what, reach) = kind.wants()?;
                let (x, y) = at(c);
                // The map's rows run south, the world's y north. A cell off the hexes (the map's rim) is not looked at.
                let (hx, hy) = g.cell_at((f64::from(x) + 0.5) * sx, (f64::from(h - y) - 0.5) * sy)?;
                let near = (-reach..=reach).flat_map(|dy| (-reach..=reach).map(move |dx| (i64::from(hx) + dx, i64::from(hy) + dy)));
                let has = self.is((hx, hy), what)
                    || near
                        .filter(|&(x, y)| x >= 0 && y >= 0 && x < i64::from(g.w) && y < i64::from(g.h))
                        .any(|(x, y)| self.is((x as u32, y as u32), what));
                (!has).then_some(kind)
            })
            .collect();

        areas(&mut wrong, w, h).into_iter().map(|(kind, cells, c)| Disagreement { kind, cells, at: at(c) }).collect()
    }

    /// The stretches of road, [`SHORTEST_BARE`] hexes or more, no road tile is near of (the armies follow them all the same), the longest first: their hexes and the cell
    /// of the first.
    pub fn bare_roads(&self, w: u32, h: u32, kinds: &[Kind]) -> Vec<(usize, (u32, u32))> {
        let g = self.hex.grid;
        let n = g.w as usize * g.h as usize;
        let (sx, sy) = (g.world.0 / f64::from(w), g.world.1 / f64::from(h));
        let mut near = vec![false; n];
        for c in (0..kinds.len()).filter(|&c| kinds[c] == Kind::Road) {
            let (x, y) = (c as u32 % w, c as u32 / w);
            let Some((hx, hy)) = g.cell_at((f64::from(x) + 0.5) * sx, (f64::from(h - y) - 0.5) * sy) else { continue };
            for ry in hy.saturating_sub(2)..=(hy + 2).min(g.h - 1) {
                for rx in hx.saturating_sub(2)..=(hx + 2).min(g.w - 1) {
                    near[(ry * g.w + rx) as usize] = true;
                }
            }
        }

        let mut bare: Vec<Option<()>> =
            (0..n).map(|i| (!near[i] && self.is((i as u32 % g.w, i as u32 / g.w), Hex::Road)).then_some(())).collect();
        areas(&mut bare, g.w, g.h)
            .into_iter()
            .filter(|a| a.1 >= SHORTEST_BARE)
            .map(|((), hexes, i)| {
                let (x, y) = g.centre((i as u32 % g.w, i as u32 / g.w));
                (hexes, (((x / sx) as u32).min(w - 1), (f64::from(h) - y / sy).clamp(0.0, f64::from(h - 1)) as u32))
            })
            .collect()
    }
}

/// The connected areas of a grid's marked cells of one kind: the kind, how many cells, the first; the largest first. Clears the marks.
fn areas<K: Copy + PartialEq>(marks: &mut [Option<K>], w: u32, h: u32) -> Vec<(K, usize, usize)> {
    let mut out = vec![];
    for first in 0..marks.len() {
        let Some(kind) = marks[first].take() else { continue };
        let mut open = vec![first];
        let mut cells = 0;
        while let Some(c) = open.pop() {
            cells += 1;
            let (x, y) = (c as u32 % w, c as u32 / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let n = (ny * w + nx) as usize;
                    if marks[n] == Some(kind) {
                        marks[n] = None;
                        open.push(n);
                    }
                }
            }
        }

        out.push((kind, cells, first));
    }

    out.sort_by_key(|a| std::cmp::Reverse(a.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_are_told_apart_and_counted() {
        let m = |c: char| (c != '.').then_some(c);
        let mut marks: Vec<Option<char>> = "aa..b\n..a.b\nc....".chars().filter(|c| *c != '\n').map(m).collect();
        assert_eq!(areas(&mut marks, 5, 3), [('a', 3, 0), ('b', 2, 4), ('c', 1, 10)]);
        assert!(marks.iter().all(Option::is_none));
    }

    #[test]
    fn the_sets_kinds() {
        for (set, kind) in [
            ("grass_04", Kind::Ground),
            ("sea", Kind::Sea),
            ("sea_coast_outer", Kind::Coast),
            ("roads_climate", Kind::Road),
            ("river_mouth", Kind::Either),
            ("alpine_mountains", Kind::Either),
            ("tdd_mordor_plains_01", Kind::Ground),
        ] {
            assert_eq!(Kind::of_set(set), kind, "{set}");
        }
    }
}
