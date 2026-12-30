//! Where a battle map lets battles be fought off the battle catchment areas: the no-go map (`nogo.dds`), a colour a cell. BOB makes two
//! bits of `locations.blm.mask0` of it and the game moves an open field battle to the nearest point whose 8 x 8 cells all have its bit
//! (docs/re/terry.md, "The no-go map").

use wce_tile::battle_map::context::PlacedMap;

use crate::cells::{CellLayer, Rgba};

/// The cells about a battle's point, each way: from `-REACH` to `REACH - 1`.
pub const REACH: i32 = 4;

/// What may be fought at a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allowed {
    Land,
    Sea,
    Nothing,
}

impl Allowed {
    pub const ALL: [Self; 3] = [Self::Land, Self::Sea, Self::Nothing];

    /// Its colour in the kit's image.
    pub fn colour(self) -> Rgba {
        match self {
            Self::Land => [0, 174, 0, 255],
            Self::Sea => [0, 139, 185, 255],
            Self::Nothing => [255, 0, 0, 255],
        }
    }

    /// What a colour of the image stands for: any that is not of the first two allows nothing.
    pub fn of(c: Rgba) -> Self {
        [Self::Land, Self::Sea].into_iter().find(|a| a.colour()[..3] == c[..3]).unwrap_or(Self::Nothing)
    }

    /// Its bit in `locations.blm.mask0` (the game's `AM_LAND`, `AM_SEA`).
    pub fn bit(self) -> u16 {
        match self {
            Self::Land => 2,
            Self::Sea => 4,
            Self::Nothing => 0,
        }
    }

    pub fn told(self) -> &'static str {
        match self {
            Self::Land => "land battles",
            Self::Sea => "sea battles",
            Self::Nothing => "no battles",
        }
    }
}

/// The cells about a point ([`REACH`]).
pub const CELLS: usize = (4 * REACH * REACH) as usize;

/// How many of the cells about a point are off the map or don't allow a battle: with any, it can't be put there.
pub fn blocked(l: &CellLayer, what: Allowed, (x, y): (i32, i32)) -> usize {
    let on = |x: i32, y: i32| x >= 0 && y >= 0 && x < l.width() as i32 && y < l.height() as i32;
    let cells = (y - REACH..y + REACH).flat_map(|y| (x - REACH..x + REACH).map(move |x| (x, y)));
    cells.filter(|&(x, y)| !on(x, y) || Allowed::of(l.colour(x as u32, y as u32)) != what).count()
}

/// Whether a battle can be put at a point.
pub fn fits(l: &CellLayer, what: Allowed, at: (i32, i32)) -> bool {
    blocked(l, what, at) == 0
}

/// What the tiles of a set allow on a map without a no-go map, as Terry's guide has it and most of `main_attila_map`: sea battles on the
/// sea, nothing on settlements, mountains, cliffs, lakes, deep rivers and what is made not to be crossed, land battles on the rest.
pub fn of_set(set: &str) -> Allowed {
    let s = set.to_ascii_lowercase();
    let river = s.starts_with("river") && !s.contains("shallow");
    let blocked = ["settlement", "mountain", "cliff", "lake", "impass"].iter().any(|w| s.contains(w));
    match s.as_str() {
        "sea" => Allowed::Sea,
        _ if river || (blocked && !s.starts_with("roads")) => Allowed::Nothing,
        _ => Allowed::Land,
    }
}

/// A no-go map for a map that has none, from its tiles' sets ([`of_set`]); nothing is allowed where no tile is.
pub fn from_tiles(placed: &PlacedMap) -> CellLayer {
    let mut l = CellLayer::filled(placed.width, placed.height, true, Allowed::Nothing.colour());
    for p in &placed.placements {
        // `terrain\tiles\battle\<set>\<tile>`
        let what = p.location.split(['\\', '/']).nth(3).map_or(Allowed::Nothing, of_set);
        let r = p.rect();
        for y in r[1].max(0)..r[3].min(placed.height as i32) {
            for x in r[0].max(0)..r[2].min(placed.width as i32) {
                l.paint(x as u32, y as u32, what.colour());
            }
        }
    }

    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_battle_needs_all_the_cells_about_it() {
        let mut l = CellLayer::filled(20, 20, true, Allowed::Land.colour());
        assert!(fits(&l, Allowed::Land, (4, 4)) && fits(&l, Allowed::Land, (16, 16)));
        assert!(!fits(&l, Allowed::Land, (3, 4)) && !fits(&l, Allowed::Land, (16, 17)) && !fits(&l, Allowed::Sea, (8, 8)));
        assert_eq!((blocked(&l, Allowed::Land, (3, 4)), blocked(&l, Allowed::Sea, (8, 8))), (8, CELLS));
        // The cells go one further to the north-west.
        l.paint(6, 6, Allowed::Nothing.colour());
        assert!(!fits(&l, Allowed::Land, (10, 10)) && fits(&l, Allowed::Land, (11, 10)));
        assert!(!fits(&l, Allowed::Land, (4, 6)) && fits(&l, Allowed::Land, (6, 11)));
    }

    #[test]
    fn other_colours_allow_nothing() {
        assert_eq!(Allowed::of([0, 174, 0, 0]), Allowed::Land);
        assert_eq!(Allowed::of([255, 255, 255, 255]), Allowed::Nothing);
    }

    #[test]
    fn sets_allow_what_can_be_crossed() {
        let of = |s: &str| of_set(s);
        assert_eq!(["sea", "SEA"].map(of), [Allowed::Sea; 2]);
        assert_eq!(["sea_coast", "roads_mountain", "river_shallow", "dunes"].map(of), [Allowed::Land; 4]);
        assert_eq!(["river_ford", "settlement_western_cities", "atlantic_mountains", "lakes"].map(of), [Allowed::Nothing; 4]);
    }
}
