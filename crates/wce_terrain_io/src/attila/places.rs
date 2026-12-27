//! Where a campaign's armies, navies and agents may start: a cell of land or sea nothing else stands on, or a settlement of their
//! faction's. The map's hex cells tell the sea from the land, and the ground nobody walks on.

use std::collections::HashMap;
use std::sync::Arc;

use wce_terrain::campaign_characters::{ForceKind, Place, TableCharacter};

use super::cities::Cities;
use super::hex::HexGrid;
use super::movement::Movement;

type Cell = (u32, u32);

/// A campaign map's places.
#[derive(Clone)]
pub struct Places {
    movement: Arc<Movement>,

    /// The settlements' cells: their region's key, and the main one's by region.
    slots: HashMap<Cell, String>,
    main: HashMap<String, Cell>,

    /// Whether a region's settlement has a port, and how many slots besides it and the main one.
    counts: HashMap<String, (bool, usize)>,
}

/// What stands where in the start's tables, to check places against.
pub struct Standing {
    /// The settlements by region key: their id and their owner's.
    settlements: HashMap<String, (String, String)>,

    /// Who stands on a cell, and the army in a settlement: the character's id.
    cells: HashMap<Cell, String>,
    stationed: HashMap<String, String>,
}

impl Standing {
    #[must_use]
    pub fn new(characters: &[TableCharacter], settlements: &HashMap<String, (String, String)>) -> Self {
        let mut out = Self {
            settlements: settlements.iter().map(|(id, (region, owner))| (region.clone(), (id.clone(), owner.clone()))).collect(),
            cells: HashMap::new(),
            stationed: HashMap::new(),
        };
        // Those with a force first: others may stand with them (a horde's family), and moving onto them is moving onto the force.
        for c in
            characters.iter().filter(|c| c.alive && c.force.is_some()).chain(characters.iter().filter(|c| c.alive && c.force.is_none()))
        {
            match &c.place {
                Place::Cell(cell) => {
                    out.cells.entry(*cell).or_insert_with(|| c.id.clone());
                }
                Place::Settlement(s) if c.force.is_some() => {
                    out.stationed.entry(s.clone()).or_insert_with(|| c.id.clone());
                }
                _ => {}
            }
        }
        out
    }
}

impl Places {
    #[must_use]
    pub fn new(movement: Arc<Movement>, cities: &Cities) -> Self {
        let cell = |s: &super::cities::CitySlot| (u32::from(s.cell.0), u32::from(s.cell.1));
        let mut counts: HashMap<String, (bool, usize)> = HashMap::new();
        for s in &cities.slots {
            let n = counts.entry(s.region.clone()).or_default();
            match s.kind.as_str() {
                "port" => n.0 = true,
                "secondary" => n.1 += 1,
                _ => {}
            }
        }
        Self {
            counts,
            movement,
            slots: cities.slots.iter().map(|s| (cell(s), s.region.clone())).collect(),
            main: cities.slots.iter().filter(|s| s.index == 0).map(|s| (s.region.clone(), cell(s))).collect(),
        }
    }

    /// These with a region's town on `cells` instead, the main one's first.
    #[must_use]
    pub fn with_town(&self, region: &str, cells: &[Cell]) -> Self {
        let mut out = self.clone();
        out.slots.retain(|_, r| r != region);
        out.slots.extend(cells.iter().map(|c| (*c, region.to_owned())));
        out.main.extend(cells.first().map(|c| (region.to_owned(), *c)));
        out
    }

    #[must_use]
    pub fn grid(&self) -> &HexGrid {
        &self.movement.hexes().grid
    }

    /// The cell those who start in a region's settlement stand on.
    #[must_use]
    pub fn settlement_cell(&self, region: &str) -> Option<Cell> {
        self.main.get(region).copied()
    }

    /// The settlements' slots: their cells, and the regions they are of.
    pub fn slots(&self) -> impl Iterator<Item = (Cell, &str)> {
        self.slots.iter().map(|(c, r)| (*c, r.as_str()))
    }

    /// Whether a region's settlement has a port on the map, and how many slots besides it and the main one.
    #[must_use]
    pub fn slot_counts(&self, region: &str) -> (bool, usize) {
        self.counts.get(region).copied().unwrap_or_default()
    }

    /// The region a cell of land is of.
    #[must_use]
    pub fn region(&self, cell: Cell) -> Option<&str> {
        let hexes = self.movement.hexes();
        if cell.0 >= hexes.grid.w || cell.1 >= hexes.grid.h || self.movement.sea(cell) == Some(true) {
            return None;
        }
        hexes.regions.get(usize::from(hexes.region(cell))).map(String::as_str)
    }

    /// The place `cell` is for a character of `faction` (its id in the start) leading `force`: the cell, or the settlement there.
    ///
    /// # Errors
    ///
    /// Why it can't start there.
    pub fn at(&self, cell: Cell, id: &str, faction: &str, force: Option<ForceKind>, standing: &Standing) -> Result<Place, String> {
        let grid = self.grid();
        if cell.0 >= grid.w || cell.1 >= grid.h || cell == (0, 0) {
            return Err("off the map".to_owned());
        }

        if let Some(region) = self.slots.get(&cell) {
            if force == Some(ForceKind::Navy) {
                return Err("a navy starts at sea, not in a settlement".to_owned());
            }
            let Some((settlement, owner)) = standing.settlements.get(region) else { return Err(format!("{region} is not in the start")) };
            if owner != faction {
                return Err(format!("the settlement of {region} is another faction's"));
            }
            if force.is_some() && standing.stationed.get(settlement).is_some_and(|s| s != id) {
                return Err(format!("an army is in the settlement of {region} already"));
            }
            return Ok(Place::Settlement(settlement.clone()));
        }

        match (self.movement.sea(cell), force) {
            (Some(false), Some(ForceKind::Navy)) => return Err("a navy starts at sea".to_owned()),
            (Some(true), Some(ForceKind::Army)) => return Err("an army starts on land".to_owned()),
            (Some(true), None) => return Err("an agent starts on land".to_owned()),
            _ if self.movement.hexes().impassable(cell) => return Err("nobody can walk there".to_owned()),
            _ => {}
        }
        if standing.cells.get(&cell).is_some_and(|s| s != id) {
            return Err("someone stands there already".to_owned());
        }
        Ok(Place::Cell(cell))
    }

    /// The nearest free cell to `cell`, for a character that must leave where it is.
    #[must_use]
    pub fn near(&self, cell: Cell, id: &str, faction: &str, force: Option<ForceKind>, standing: &Standing) -> Option<Place> {
        const REACH: i64 = 12;
        let mut around: Vec<(i64, Cell)> = (-REACH..=REACH)
            .flat_map(|dy| (-REACH..=REACH).map(move |dx| (dx, dy)))
            .filter_map(|(dx, dy)| {
                let at = (u32::try_from(i64::from(cell.0) + dx).ok()?, u32::try_from(i64::from(cell.1) + dy).ok()?);
                Some((dx * dx + dy * dy, at))
            })
            .collect();
        around.sort_unstable();
        around.into_iter().find_map(|(_, c)| self.at(c, id, faction, force, standing).ok().filter(|p| matches!(p, Place::Cell(_))))
    }
}

#[cfg(test)]
mod tests {
    use super::super::roads::HexMap;
    use super::*;

    fn character(id: &str, place: Place, force: Option<ForceKind>) -> TableCharacter {
        TableCharacter {
            id: id.to_owned(),
            faction: "1".to_owned(),
            kind: "general".to_owned(),
            names: Default::default(),
            age: 30,
            male: true,
            alive: true,
            leader: false,
            progenitor: false,
            party: String::new(),
            in_pool: false,
            art_set: String::new(),
            own_unit: String::new(),
            place,
            force,
            units: vec![],
            horde: false,
        }
    }

    #[test]
    fn armies_on_land_navies_at_sea_and_settlements_their_owners() {
        let grid = HexGrid { w: 20, h: 20, world: (20.0, 20.0) };
        // The columns from 10 on are sea.
        // The land's cell 8, 8 is its area 1, a mountain.
        let area = |cell| if cell == (8, 8) { 1 << 9 } else { 0 };
        let mut hex = HexMap::of_regions(grid, vec!["land".to_owned(), "sea".to_owned()], |c| u16::from(c.0 >= 10) | area(c));
        hex.close_area(0, 1);
        let places = Places {
            movement: Arc::new(Movement::of(hex, vec![Some(false), Some(true)])),
            slots: [((4, 4), "land".to_owned())].into(),
            main: [("land".to_owned(), (4, 4))].into(),
            counts: HashMap::new(),
        };
        let settlements = [("20".to_owned(), ("land".to_owned(), "1".to_owned()))].into();
        let there = [
            character("a", Place::Settlement("20".to_owned()), Some(ForceKind::Army)),
            character("b", Place::Cell((5, 4)), Some(ForceKind::Army)),
        ];
        let s = Standing::new(&there, &settlements);
        let (army, navy) = (Some(ForceKind::Army), Some(ForceKind::Navy));
        assert_eq!(places.at((6, 6), "a", "1", army, &s), Ok(Place::Cell((6, 6))));
        assert!(places.at((12, 6), "a", "1", army, &s).is_err());
        assert!(places.at((8, 8), "a", "1", army, &s).is_err() && places.at((8, 8), "a", "1", None, &s).is_err());
        assert_eq!((places.region((8, 8)), places.region((12, 6))), (Some("land"), None));
        assert!(places.at((6, 6), "a", "1", navy, &s).is_err());
        assert_eq!(places.at((12, 6), "a", "1", navy, &s), Ok(Place::Cell((12, 6))));
        assert!(places.at((5, 4), "a", "1", army, &s).is_err());
        assert_eq!(places.at((5, 4), "b", "1", army, &s), Ok(Place::Cell((5, 4))));
        // The settlement: its army's, any agent's of its owner, no other faction's.
        assert_eq!(places.at((4, 4), "a", "1", army, &s), Ok(Place::Settlement("20".to_owned())));
        assert!(places.at((4, 4), "b", "1", army, &s).is_err());
        assert_eq!(places.at((4, 4), "c", "1", None, &s), Ok(Place::Settlement("20".to_owned())));
        assert!(places.at((4, 4), "c", "2", None, &s).is_err());
        assert!(places.at((20, 4), "a", "1", army, &s).is_err());
        assert!(matches!(places.near((4, 4), "c", "2", army, &s), Some(Place::Cell(c)) if c != (4, 4) && c != (5, 4)));
    }
}
