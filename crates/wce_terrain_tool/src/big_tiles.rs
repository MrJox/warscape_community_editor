//! The tiles a cell brush would break: painting a part of a tile that covers many cells (a mountain) takes all of it away, and when its
//! set has none of a cell the rest of its cells stay empty. They are outlined under the brush before it paints.

use std::collections::{HashMap, HashSet};

use wce_foundation::math::Float3;
use wce_scene::render_scene::{Overlay, OverlayVertex};
use wce_terrain::cells::{CellLayer, Rgba};
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::fill::rotate_in_tile_space;
use wce_tile::battle_map::tile_db::{Tile, TileDatabase};
use wce_tile_editor::tile_document::context::Frame;

const COLOUR: u32 = 0xFF32_3CF0;

/// A cell of the map.
type Cell = (i64, i64);

/// A tile a stroke would take away, and what would be left of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Broken {
    pub cells: HashSet<Cell>,

    /// How many of its cells would be left with no tile.
    pub empty: usize,
}

/// Where the brush is: its cells' box (end exclusive), and which of them it paints.
pub struct Reach<'a> {
    pub rect: [i64; 4],
    pub paints: &'a dyn Fn(Cell) -> bool,
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").trim_matches('\\').to_lowercase()
}

fn cells_of(p: &MapPlacement, t: &Tile) -> HashSet<Cell> {
    let cells = (0..t.height).flat_map(|y| (0..t.width).map(move |x| (x, y)));
    cells
        .filter(|&(x, y)| t.subtile_masked_valid(x, y))
        .map(|(x, y)| rotate_in_tile_space(t.width, t.height, p.rotation, x, y))
        .map(|(x, y)| (i64::from(p.x + x), i64::from(p.y + y)))
        .collect()
}

/// The tiles that painting `colour` at `reach` on the tile map would take away and leave holes of. Cells painted already (a stroke going
/// on) count as painted.
pub fn broken(db: &TileDatabase, map: &PlacedMap, layer: &CellLayer, colour: Rgba, reach: &Reach) -> Vec<Broken> {
    let [x0, y0, x1, y1] = reach.rect;
    let new = db.id_of_colour([colour[0], colour[1], colour[2]]);
    let small: HashSet<usize> = db.tiles.iter().filter(|t| (t.width, t.height) == (1, 1)).filter_map(|t| t.set).collect();
    let mut known: HashMap<&str, Option<usize>> = HashMap::new();
    let mut out: Vec<Broken> = vec![];
    for p in &map.placements {
        let [px0, py0, px1, py1] = p.rect().map(i64::from);
        if p.w * p.h <= 1 || px0 >= x1 || px1 <= x0 || py0 >= y1 || py1 <= y0 {
            continue;
        }

        let tile = *known.entry(&p.location).or_insert_with(|| {
            let at = norm(&p.location);
            db.tiles.iter().position(|t| norm(&t.location) == at)
        });
        let Some(t) = tile.map(|t| &db.tiles[t]) else { continue };
        let stays = new == t.id || t.set.is_some_and(|s| db.sets[s].id == new);
        if stays || t.set.is_some_and(|s| small.contains(&s)) {
            continue;
        }

        let inside = |&(x, y): &Cell| x >= 0 && y >= 0 && x < i64::from(layer.width()) && y < i64::from(layer.height());
        let cells: HashSet<Cell> = cells_of(p, t).into_iter().filter(inside).collect();
        let painted = |c: &Cell| (reach.paints)(*c) || layer.colour(c.0 as u32, c.1 as u32)[..3] == colour[..3];
        let empty = cells.iter().filter(|c| !painted(c)).count();
        if empty > 0 && empty < cells.len() {
            out.push(Broken { cells, empty });
        }
    }
    out
}

/// What is told of them.
pub fn text(broken: &[Broken]) -> Option<String> {
    let empty: usize = broken.iter().map(|b| b.empty).sum();
    match broken {
        [] => None,
        [one] => Some(format!(
            "The outlined tile goes whole: it covers {} cells and nothing smaller fits,\nso {empty} stay empty unless painted too.",
            one.cells.len()
        )),
        _ => Some(format!(
            "The {} outlined tiles go whole and nothing smaller fits:\n{empty} of their cells stay empty unless painted too.",
            broken.len()
        )),
    }
}

/// Their outlines on the ground.
pub fn outlines(broken: &[Broken], frame: &Frame, ground: &dyn Fn(f64, f64) -> f32) -> Option<Overlay> {
    /// Points a cell's side, for the ground's relief.
    const STEPS: i64 = 2;
    let mut lines = vec![];
    for b in broken {
        for &(x, y) in &b.cells {
            let sides = [((0, -1), (0, 0), (1, 0)), ((0, 1), (0, 1), (1, 1)), ((-1, 0), (0, 0), (0, 1)), ((1, 0), (1, 0), (1, 1))];
            for (beside, from, to) in sides {
                if b.cells.contains(&(x + beside.0, y + beside.1)) {
                    continue;
                }
                let points: Vec<Float3> = (0..=STEPS)
                    .map(|k| {
                        let t = k as f64 / STEPS as f64;
                        let at = |o: i64, a: i64, b: i64| (o + a) as f64 + (b - a) as f64 * t;
                        let (fx, fz) = frame.from_map.apply(at(x, from.0, to.0), at(y, from.1, to.1));
                        Float3::new(fx as f32, ground(fx, fz) + 1.0, fz as f32)
                    })
                    .collect();
                lines.extend(points.windows(2).flat_map(|w| [w[0], w[1]]).map(|p| OverlayVertex { p, rgba: COLOUR }));
            }
        }
    }
    (!lines.is_empty()).then(|| Overlay { lines, depth_test: false, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wce_tile::battle_map::tile_db::TileSet;

    #[test]
    fn a_big_tile_painted_in_part_is_told_of() {
        let set = |name: &str, r: f32, id: u32| TileSet { name: name.to_owned(), colour: [r, 0.0, 0.0], id, ..Default::default() };
        let tile = |location: &str, set: usize, w: i32, h: i32, id: u32| Tile {
            location: location.to_owned(),
            set: Some(set),
            width: w,
            height: h,
            id,
            ..Default::default()
        };
        let db = TileDatabase {
            sets: vec![set("mountain", 10.0, 0x8000_0001), set("grass", 20.0, 0x8000_0002)],
            tiles: vec![tile("m\\3x2", 0, 3, 2, 1), tile("g\\2x2", 1, 2, 2, 2), tile("g\\1x1", 1, 1, 1, 3)],
            ..Default::default()
        };
        let at = |location: &str, x: i32, y: i32, w: i32, h: i32, rotation: u16| MapPlacement {
            location: location.to_owned(),
            x,
            y,
            w,
            h,
            rotation,
            ..Default::default()
        };
        let map = PlacedMap {
            width: 10,
            height: 10,
            placements: vec![at("m/3x2", 1, 1, 3, 2, 0x20), at("g\\2x2", 5, 5, 2, 2, 0)],
            ..Default::default()
        };
        let (mountain, grass) = ([10, 0, 0, 255], [20, 0, 0, 255]);
        let mut layer = CellLayer::filled(10, 10, false, mountain);
        let find = |layer: &CellLayer, colour, rect: [i64; 4]| {
            broken(&db, &map, layer, colour, &Reach { rect, paints: &|(x, y)| x >= rect[0] && y >= rect[1] && x < rect[2] && y < rect[3] })
        };

        // Turned, it is 2 across and 3 down.
        let one = find(&layer, grass, [2, 3, 3, 4]);
        assert_eq!((one.len(), one[0].cells.len(), one[0].empty), (1, 6, 5));
        assert!(one[0].cells.contains(&(2, 3)) && !one[0].cells.contains(&(3, 1)));
        assert!(text(&one).is_some_and(|t| t.contains("covers 6 cells")));

        // All of it, its own set, beside it, and a tile whose set has one of a cell.
        assert!(find(&layer, grass, [1, 1, 3, 4]).is_empty());
        assert!(find(&layer, mountain, [2, 3, 3, 4]).is_empty());
        assert!(find(&layer, grass, [3, 1, 4, 2]).is_empty());
        assert!(find(&layer, mountain, [5, 5, 6, 6]).is_empty());

        // What the stroke has painted already.
        layer.paint(1, 1, grass);
        assert_eq!(find(&layer, grass, [2, 3, 3, 4])[0].empty, 4);
    }
}
