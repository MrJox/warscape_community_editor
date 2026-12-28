//! The cell images of a map that ships built (docs/plans/terrain_finish.md, Phase 2): a pack's `terrain.tile_list` has the tiles BOB
//! placed, not the colours it placed them for. Each cell gets the colour of the tile set (a tile without one: the tile's) and the climate
//! of the placement on it, so the map is painted and repaired (`fill::local`) as a kit map is; [`splice`] puts the repaired placements
//! into the shipped list, every placement that stayed with its own bytes.

use std::collections::HashMap;

use super::fill::local::{ALSO_PLACED, GEOMETRY, LAYERS};
use super::fill::{lf_range, lf_window, rotate_in_tile_space};
use super::tile_db::TileDatabase;
use super::tile_list::{TileList, TileListPlacement};

/// The images of a list, a colour per cell (black: nothing on it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacedCells {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<[u8; 3]>,
    pub climates: Vec<[u8; 3]>,

    /// Placements of tiles the database does not have, and those whose tile no colour names: their cells are black.
    pub unknown: usize,
}

fn rgb(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| v as u8)
}

/// The colour that names a tile's set in a tile map, else the tile (none: no colour does).
fn colour_of(db: &TileDatabase, t: usize) -> Option<[u8; 3]> {
    let tile = &db.tiles[t];
    let named = |c: [f32; 3], id: u32| (c != [0.0; 3] && db.id_of_colour(rgb(c)) == id).then(|| rgb(c));
    tile.set.and_then(|s| named(db.sets[s].colour, db.sets[s].id)).or_else(|| named(tile.colour, tile.id))
}

/// Per name of the list, its tile in the database.
fn tiles_of(db: &TileDatabase, list: &TileList) -> Vec<Option<usize>> {
    let mut by_location = HashMap::new();
    for (i, t) in db.tiles.iter().enumerate() {
        by_location.entry(t.location.to_ascii_lowercase()).or_insert(i);
    }

    list.names
        .iter()
        .map(|n| {
            let (tile, variation) = n.rsplit_once('\\')?;
            let t = *by_location.get(&tile.to_ascii_lowercase())?;
            db.tiles[t].variations.iter().any(|v| v.location.eq_ignore_ascii_case(variation)).then_some(t)
        })
        .collect()
}

/// The cell images of a version 11 list.
pub fn cells_of(db: &TileDatabase, list: &TileList) -> PlacedCells {
    let [w, h] = list.battle_size;
    let n = w as usize * h as usize;
    let mut out = PlacedCells { width: w, height: h, tiles: vec![[0; 3]; n], climates: vec![[0; 3]; n], unknown: 0 };
    let tiles = tiles_of(db, list);
    let colours: Vec<Option<[u8; 3]>> = tiles.iter().map(|t| t.and_then(|t| colour_of(db, t))).collect();
    let climates: Vec<[u8; 3]> = db.climates.iter().map(|c| rgb(c.colour)).collect();
    for p in list.placements.iter().filter(|p| !matches!(p.flags & LAYERS, GEOMETRY | ALSO_PLACED)) {
        let (Some(t), Some(colour)) = (tiles.get(p.name).copied().flatten(), colours.get(p.name).copied().flatten()) else {
            out.unknown += 1;
            continue;
        };
        let tile = &db.tiles[t];
        let climate = climates.get(usize::from(p.climate)).copied().unwrap_or_default();
        for sy in 0..tile.height {
            for sx in 0..tile.width {
                if tile.masked() && !tile.subtile_masked_valid(sx, sy) {
                    continue;
                }

                let (dx, dy) = rotate_in_tile_space(tile.width, tile.height, p.flags & 0xf0, sx, sy);
                let (x, y) = (i32::from(p.x) + dx, i32::from(p.y) + dy);
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    let c = y as usize * w as usize + x as usize;
                    out.tiles[c] = colour;
                    out.climates[c] = climate;
                }
            }
        }
    }

    // A tile is given its origin cell's climate, the shared geometries under the tiles too: those cells' climates are known for sure.
    for geometry in [true, false] {
        for p in list.placements.iter().filter(|p| (p.flags & LAYERS == GEOMETRY) == geometry && p.flags & LAYERS != ALSO_PLACED) {
            let masked = tiles.get(p.name).copied().flatten().is_some_and(|t| db.tiles[t].masked());
            if !masked && (0..w as i32).contains(&i32::from(p.x)) && (0..h as i32).contains(&i32::from(p.y)) {
                out.climates[p.y as usize * w as usize + p.x as usize] = climates.get(usize::from(p.climate)).copied().unwrap_or_default();
            }
        }
    }

    out
}

/// The cells `asked` for that no placement stands on (a shared geometry is not one).
pub(super) fn uncovered(db: &TileDatabase, list: &TileList, asked: impl Fn(usize) -> bool) -> Vec<usize> {
    let [w, h] = list.battle_size;
    let mut covered = vec![false; w as usize * h as usize];
    let tiles = tiles_of(db, list);
    for p in list.placements.iter().filter(|p| p.flags & LAYERS != GEOMETRY) {
        let Some(tile) = tiles.get(p.name).copied().flatten().map(|t| &db.tiles[t]) else { continue };
        for sy in 0..tile.height {
            for sx in 0..tile.width {
                if tile.masked() && !tile.subtile_masked_valid(sx, sy) {
                    continue;
                }

                let (dx, dy) = rotate_in_tile_space(tile.width, tile.height, p.flags & 0xf0, sx, sy);
                let (x, y) = (i32::from(p.x) + dx, i32::from(p.y) + dy);
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    covered[y as usize * w as usize + x as usize] = true;
                }
            }
        }
    }

    (0..covered.len()).filter(|&c| !covered[c] && asked(c)).collect()
}

/// `repaired` (made from `shipped` by `repair_list`) as the shipped list with only the placements that changed replaced: its header, its
/// names (new ones after them) and every placement that stayed as they were, those of tiles the database lacks (`fill::local` leaves them
/// out) in their places. The indices of the new placements too.
pub fn splice(db: &TileDatabase, shipped: &TileList, repaired: &TileList) -> (TileList, Vec<usize>) {
    let all: Vec<usize> = (0..shipped.placements.len()).collect();
    let (list, change) = splice_part(db, shipped, &all, repaired);
    (list, change.added)
}

/// What two lists differ by: the indices of the first's placements that are gone, and of the second's that are new (both in order). The
/// others are the same, in the same order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListChange {
    pub gone: Vec<usize>,
    pub added: Vec<usize>,
}

/// [`splice`] where `repaired` stands for the placements `part` of the list alone (their indices, in order): the others stay.
pub fn splice_part(db: &TileDatabase, shipped: &TileList, part: &[usize], repaired: &TileList) -> (TileList, ListChange) {
    let known: Vec<bool> = tiles_of(db, shipped).iter().map(Option::is_some).collect();
    let mut out = TileList { placements: Vec::with_capacity(shipped.placements.len()), ..shipped.clone() };
    let mut names: HashMap<String, usize> = HashMap::new();
    for (i, n) in shipped.names.iter().enumerate() {
        names.entry(n.to_ascii_lowercase()).or_insert(i);
    }

    let mapped: Vec<usize> = repaired
        .names
        .iter()
        .map(|n| {
            *names.entry(n.to_ascii_lowercase()).or_insert_with(|| {
                out.names.push(n.clone());
                out.names.len() - 1
            })
        })
        .collect();
    let key = |name: usize, p: &TileListPlacement| (name, p.x, p.y, p.flags, p.climate);
    let mut stays: HashMap<_, usize> = HashMap::new();
    for p in &repaired.placements {
        *stays.entry(key(mapped[p.name], p)).or_default() += 1;
    }

    // The shipped placements that stay, in the shipped order; the repaired ones that are not among them after the shipped placement that
    // comes before them (row by row, as BOB writes them).
    let mut gone = vec![];
    for &i in part {
        let p = &shipped.placements[i];
        let stay = match stays.get_mut(&key(p.name, p)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => !known.get(p.name).copied().unwrap_or(false),
        };
        if !stay {
            gone.push(i);
        }
    }

    let mut new = vec![];
    for p in repaired.placements.iter().rev() {
        // From the end: what is left of a key are its last ones.
        if let Some(n) = stays.get_mut(&key(mapped[p.name], p)).filter(|n| **n > 0) {
            *n -= 1;
            new.push(TileListPlacement { name: mapped[p.name], ..p.clone() });
        }
    }

    new.reverse();
    let at = |p: &TileListPlacement| (p.y, p.x);
    let sizes: Vec<i32> = tiles_of(db, &out).iter().map(|t| t.map_or(1, |t| db.tiles[t].width.max(db.tiles[t].height))).collect();
    for p in &new {
        let (x, y, size) = (i32::from(p.x), i32::from(p.y), sizes[p.name]);
        let b = &mut out.bounds;
        *b = [b[0].min(x - size), b[1].min(y - size), b[2].max(x + size), b[3].max(y + size)];
    }

    let mut added = vec![];
    let mut new = new.into_iter().peekable();
    let mut skip = gone.iter().copied().peekable();
    for (i, p) in shipped.placements.iter().enumerate() {
        if skip.next_if_eq(&i).is_some() {
            continue;
        }

        while let Some(n) = new.next_if(|n| at(n) < at(p)) {
            added.push(out.placements.len());
            out.placements.push(n);
        }

        out.placements.push(p.clone());
    }

    added.extend(out.placements.len()..out.placements.len() + new.len());
    out.placements.extend(new);
    (out, ListChange { gone, added })
}

/// What `b` changed of `a`, one made from the other by [`splice_part`] (the names both have have the same indices); none when it is not
/// placements gone and new alone.
pub fn change_between(a: &TileList, b: &TileList) -> Option<ListChange> {
    let n = a.names.len().min(b.names.len());
    if a.names[..n] != b.names[..n] {
        return None;
    }

    let same =
        |p: &TileListPlacement, q: &TileListPlacement| (p.name, p.x, p.y, p.flags, p.climate) == (q.name, q.x, q.y, q.flags, q.climate);
    let (pa, pb) = (&a.placements, &b.placements);
    let start = pa.iter().zip(pb).take_while(|(p, q)| same(p, q)).count();
    let end = pa[start..].iter().rev().zip(pb[start..].iter().rev()).take_while(|(p, q)| same(p, q)).count();
    let (ma, mb) = (&pa[start..pa.len() - end], &pb[start..pb.len() - end]);
    let key = |p: &TileListPlacement| (p.name, p.x, p.y, p.flags, p.climate);
    let missing = |of: &[TileListPlacement], from: &[TileListPlacement]| {
        let mut there: HashMap<_, usize> = HashMap::new();
        for p in from {
            *there.entry(key(p)).or_default() += 1;
        }
        let gone: Vec<usize> = (0..of.len())
            .filter(|&i| match there.get_mut(&key(&of[i])) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    false
                }
                _ => true,
            })
            .collect();
        gone
    };
    let (gone, added) = (missing(ma, mb), missing(mb, ma));
    let left = |of: &[TileListPlacement], out: &[usize]| -> Vec<_> {
        let mut out = out.iter().copied().peekable();
        (0..of.len()).filter(|i| out.next_if_eq(i).is_none()).map(|i| key(&of[i])).collect()
    };
    let shift = |v: Vec<usize>| v.into_iter().map(|i| i + start).collect();
    (left(ma, &gone) == left(mb, &added)).then(|| ListChange { gone: shift(gone), added: shift(added) })
}

/// The samples under a placement (none: its tile is unknown, or it lies off the map).
fn window(db: &TileDatabase, tile: Option<usize>, p: &TileListPlacement, map: [u32; 2], field: [u32; 2]) -> Option<[usize; 4]> {
    let (t, x, y) = (tile?, u16::try_from(p.x).ok()?, u16::try_from(p.y).ok()?);
    let w = lf_window([x, y], db.tiles[t].width.max(db.tiles[t].height), map, field);
    (w[0] < w[2] && w[1] < w[3]).then_some(w)
}

/// The LF ranges of the placements `which` of a list, as BOB computes them.
pub fn set_lf_ranges(db: &TileDatabase, list: &mut TileList, which: &[usize], lf: &super::context::LfField) {
    let values = lf.values.read();
    let at = |i: usize| values.get(i).map(|&v| f32::from(v) * (1.0 / 65535.0));
    let tiles = tiles_of(db, list);
    for &i in which {
        let p = &list.placements[i];
        if let Some(w) = window(db, tiles[p.name], p, list.battle_size, [lf.w, lf.h]) {
            list.placements[i].lf = lf_range(&at, w, lf.w);
        }
    }
}

/// An LF field's samples, row by row, before and after an edit.
pub struct LfEdit<'a> {
    pub width: u32,
    pub height: u32,
    pub old: &'a [u16],
    pub new: &'a [u16],
}

/// The LF ranges of `list` after an edit of the LF. The shipped ranges are a little wider than the field's own (from the heights before
/// they were made 16 bit), so those of `shipped` move by what the edit changes under them; a placement it does not have takes the field's.
pub fn move_lf_ranges(db: &TileDatabase, shipped: &TileList, list: &mut TileList, lf: &LfEdit) {
    const BLOCK: usize = 32;
    let (fw, fh) = (lf.width as usize, lf.height as usize);
    let across = fw.div_ceil(BLOCK);
    let mut touched = vec![false; across * fh.div_ceil(BLOCK)];
    for (y, (a, b)) in lf.old.chunks(fw).zip(lf.new.chunks(fw)).enumerate().filter(|(_, (a, b))| a != b) {
        for x in (0..fw).filter(|&x| a[x] != b[x]) {
            touched[y / BLOCK * across + x / BLOCK] = true;
        }
    }

    let scale = 1.0f32 / 65535.0;
    let old = |i: usize| lf.old.get(i).map(|&v| f32::from(v) * scale);
    let new = |i: usize| lf.new.get(i).map(|&v| f32::from(v) * scale);
    let key = |l: &TileList, p: &TileListPlacement| (l.names[p.name].to_ascii_lowercase(), p.x, p.y, p.flags & (LAYERS | 0xf0));
    let known: HashMap<_, [f32; 2]> = shipped.placements.iter().map(|p| (key(shipped, p), p.lf)).collect();
    let tiles = tiles_of(db, list);
    for i in 0..list.placements.len() {
        let p = &list.placements[i];
        let Some(w) = window(db, tiles[p.name], p, list.battle_size, [lf.width, lf.height]) else { continue };
        let range = match known.get(&key(list, p)) {
            Some(was) => {
                let hit = (w[1] / BLOCK..=(w[3] - 1) / BLOCK)
                    .any(|by| (w[0] / BLOCK..=(w[2] - 1) / BLOCK).any(|bx| touched.get(by * across + bx).is_some_and(|t| *t)));
                let (a, b) = if hit { (lf_range(&old, w, lf.width), lf_range(&new, w, lf.width)) } else { ([0.0; 2], [0.0; 2]) };
                [0, 1].map(|k| if a[k] == b[k] { was[k] } else { (was[k] + b[k] - a[k]).clamp(0.0, 1.0) })
            }
            None => lf_range(&new, w, lf.width),
        };
        list.placements[i].lf = range;
    }
}

#[cfg(test)]
#[path = "placed_cells_test.rs"]
mod tests;
