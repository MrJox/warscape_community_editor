//! A fill of a part of the map (docs/plans/terrain_finish.md, Phase 2; not BOB's). BOB fills the whole map from one random sequence, so one
//! painted cell gives every cell after it another tile. Here a map's placements are **repaired** instead: those the map's images still
//! allow stay as they are, the others go, with the linked tiles (roads, rivers, coasts) beside them, and BOB's own scans fill the hole,
//! drawing from a sequence seeded by the place. A placement list the images allow entirely comes back unchanged.

use super::{MapImages, ROTATIONS, Rng, SCANS, SET_BIT, TileDatabase, TileMapFill, VARIATION_BIT, rotate_in_tile_space};
use crate::battle_map::tile_list::TileList;

/// The layer bits of a placement: a shared geometry, and a tile `also_place_tile_set` added (made again from the tile under it).
pub(in crate::battle_map) const LAYERS: u16 = 0x700;
pub(in crate::battle_map) const GEOMETRY: u16 = 0x100;
pub(in crate::battle_map) const ALSO_PLACED: u16 = 0x300;

/// How often a hole with cells no tile fits is filled again, a ring wider each time.
const WIDER: usize = 2;

/// A placement of the list by the database's indices.
#[derive(Clone, Copy, Debug)]
struct Kept {
    tile: usize,
    variation: usize,
    x: u32,
    y: u32,
    rotation: u16,
    flipped: bool,
    geometry: bool,
}

/// A line of `explicit_tiles.txt`: the tile, its variation when the line names one, its place.
struct Explicit {
    tile: usize,
    variation: Option<usize>,
    x: u32,
    y: u32,
    rotation: u16,
}

impl Explicit {
    fn is(&self, k: &Kept) -> bool {
        let variation = self.variation.is_none_or(|v| v == k.variation);
        (self.tile, self.x, self.y, self.rotation) == (k.tile, k.x, k.y, k.rotation) && variation
    }
}

impl TileMapFill<'_> {
    /// The cells of the map a tile covers.
    fn covered(&self, t: usize, x: u32, y: u32, rotation: u16) -> impl Iterator<Item = usize> + '_ {
        let tile = &self.db.tiles[t];
        (0..tile.height).flat_map(move |sy| (0..tile.width).map(move |sx| (sx, sy))).filter_map(move |(sx, sy)| {
            if tile.masked() && !tile.subtile_masked_valid(sx, sy) {
                return None;
            }

            let (dx, dy) = rotate_in_tile_space(tile.width, tile.height, rotation, sx, sy);
            let (px, py) = (x + dx as u32, y + dy as u32);
            (px < self.w && py < self.h).then(|| self.cell(px, py))
        })
    }

    /// Whether the cells under a placement allow it (`test_final_tile_position`'s test of a cell; its links are not looked at).
    fn allowed(&self, k: &Kept) -> bool {
        let db = self.db;
        let tile = &db.tiles[k.tile];
        let shared_of = |s: usize| db.set_from_name(&db.sets[s].shared_geometry);
        let mine = tile.set.and_then(shared_of);
        let set_id = tile.set.map(|s| db.sets[s].id);
        let mut last = None;
        self.covered(k.tile, k.x, k.y, k.rotation).all(|c| {
            let id = self.ids[c];
            if last == Some(id) {
                return true;
            }

            last = Some(id);
            if id == 0 {
                false
            } else if k.geometry {
                let there = if id & SET_BIT != 0 { db.set_from_id(id) } else { None };
                matches!((mine, there), (Some(a), Some(b)) if shared_of(b).is_some_and(|c| a == b || a == c))
            } else if id & SET_BIT != 0 {
                set_id == Some(id)
            } else {
                let variation = id & VARIATION_BIT == 0 || ((id & !VARIATION_BIT) >> 16) as usize == k.variation;
                variation && db.tiles_match(id, tile.id)
            }
        })
    }

    /// The climate BOB gives a placement: its origin cell's, a masked turnable tile's its first own cell's.
    fn climate_of(&self, t: usize, x: u32, y: u32, rotation: u16) -> u32 {
        let tile = &self.db.tiles[t];
        let own = (tile.masked() && tile.random_rotatable).then(|| self.covered(t, x, y, rotation).next()).flatten();
        self.climates[own.unwrap_or_else(|| self.cell(x, y))]
    }

    fn explicit_lines(&self, text: &str) -> Vec<Explicit> {
        text.lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                let [x, y, location, rotation, ..] = parts[..] else { return None };
                let (x, y) = (x.parse().ok()?, y.parse().ok()?);
                let rotation = ROTATIONS[["0", "90", "180", "270"].iter().position(|r| *r == rotation)?];
                let (tile, variation) = self.tile_at(location)?;
                (x < self.w && y < self.h).then_some(Explicit { tile, variation, x, y, rotation })
            })
            .collect()
    }

    /// A tile, or a tile's variation, by its location.
    fn tile_at(&self, location: &str) -> Option<(usize, Option<usize>)> {
        let tiles = &self.db.tiles;
        if let Some(t) = tiles.iter().position(|t| t.location.eq_ignore_ascii_case(location)) {
            return Some((t, None));
        }

        let (tile, variation) = location.rsplit_once('\\')?;
        tiles
            .iter()
            .enumerate()
            .filter(|(_, t)| t.location.eq_ignore_ascii_case(tile))
            .find_map(|(i, t)| t.variations.iter().position(|v| v.location.eq_ignore_ascii_case(variation)).map(|v| (i, Some(v))))
    }

    /// The list's placements by the database's indices; those of tiles it doesn't have are left out (their cells are filled again).
    fn kept(&self, list: &TileList) -> Vec<Kept> {
        let mut tiles = std::collections::HashMap::new();
        for (i, t) in self.db.tiles.iter().enumerate() {
            tiles.entry(t.location.to_ascii_lowercase()).or_insert(i);
        }

        let names: Vec<Option<(usize, usize)>> = list
            .names
            .iter()
            .map(|n| {
                let lower = n.to_ascii_lowercase();
                let (tile, variation) = lower.rsplit_once('\\')?;
                let t = *tiles.get(tile)?;
                self.db.tiles[t].variations.iter().position(|v| v.location.eq_ignore_ascii_case(variation)).map(|v| (t, v))
            })
            .collect();

        list.placements
            .iter()
            .filter(|p| p.flags & LAYERS != ALSO_PLACED)
            .filter_map(|p| {
                let (tile, variation) = names.get(p.name).copied().flatten()?;
                let (x, y) = (u32::try_from(p.x).ok()?, u32::try_from(p.y).ok()?);
                (x < self.w && y < self.h).then_some(Kept {
                    tile,
                    variation,
                    x,
                    y,
                    rotation: p.flags & 0xf0,
                    flipped: p.flags & 4 != 0,
                    geometry: p.flags & LAYERS == GEOMETRY,
                })
            })
            .collect()
    }

    /// Per tile, whether its set has tiles that link to others (a road's end has no link of its own, but gives way to its middle).
    fn linked(&self) -> Vec<bool> {
        let tiles = &self.db.tiles;
        let mut sets = vec![false; self.db.sets.len()];
        for t in tiles.iter().filter(|t| !t.links.is_empty() || !t.link_targets.is_empty()) {
            if let Some(s) = t.set {
                sets[s] = true;
            }
        }

        tiles.iter().map(|t| t.set.is_some_and(|s| sets[s])).collect()
    }

    fn on_river(&self, t: usize) -> bool {
        self.db.tiles[t].set.is_some_and(|s| self.db.sets[s].name.starts_with("river"))
    }

    /// The cells of `cells` and those up to `ring` around them.
    fn around(&self, cells: &[usize], ring: u32) -> Vec<bool> {
        let mut out = vec![false; self.ids.len()];
        for &c in cells {
            let (x, y) = (c as u32 % self.w, c as u32 / self.w);
            for py in y.saturating_sub(ring)..=(y + ring).min(self.h - 1) {
                for px in x.saturating_sub(ring)..=(x + ring).min(self.w - 1) {
                    out[(py * self.w + px) as usize] = true;
                }
            }
        }

        out
    }

    /// Fills the holes of `kept` (all of the map's placements the images allow): the scans over the cells a tile reaching a hole can
    /// stand on.
    fn fill_holes(&mut self, kept: &[Kept], holes: &[usize], explicit: &[&Explicit], seed: u32) {
        let mut placed: std::collections::HashMap<(usize, usize), i32> = std::collections::HashMap::new();
        for geometry in [true, false] {
            for k in kept.iter().filter(|k| k.geometry == geometry) {
                let index = *placed.entry((k.tile, k.variation)).or_insert_with(|| {
                    self.placed.push((k.tile, k.variation));
                    self.placed.len() as i32
                });
                let climate = self.climate_of(k.tile, k.x, k.y, k.rotation);
                let at = self.place_index(k.x, k.y, k.tile, index, k.rotation, climate, geometry);
                if let Some(c) = at {
                    self.layers[usize::from(geometry)][c].flipped = k.flipped;
                }
            }
        }

        if holes.is_empty() && explicit.is_empty() {
            return;
        }

        // The cells from which a tile reaches a hole, and the linked tiles near enough for the scans to ask for.
        let reach = self.db.tiles.iter().map(|t| t.width.max(t.height)).max().unwrap_or(1) as u32;
        let mut rows: std::collections::BTreeMap<u32, Vec<(u32, u32)>> = std::collections::BTreeMap::new();
        for &c in holes {
            let (x, y) = (c as u32 % self.w, c as u32 / self.w);
            for py in y.saturating_sub(reach - 1)..=y {
                rows.entry(py).or_default().push((x.saturating_sub(reach - 1), x));
            }
        }

        let mut from = vec![];
        for (y, mut spans) in rows {
            spans.sort_unstable();
            let mut next = 0;
            for (a, b) in spans {
                from.extend((a.max(next)..=b).map(|x| (x, y)));
                next = next.max(b + 1);
            }
        }

        let near = self.around(holes, reach + 1);
        for k in kept.iter().filter(|k| !k.geometry) {
            if near[self.cell(k.x, k.y)] {
                self.add_tile_to_link_map(k.x, k.y, k.tile, k.rotation);
            }
        }

        self.rng = Rng(seed);
        for e in explicit {
            let v = e.variation.unwrap_or_else(|| self.rng.below(self.db.tiles[e.tile].variations.len() as u32) as usize);
            let climate = self.climates[self.cell(e.x, e.y)];
            self.place_tile(e.x, e.y, e.tile, v, e.rotation, climate, false);
        }

        for scan in SCANS {
            self.scan_cells(scan, from.iter().copied());
        }

        // The rivers' ways again when one of their tiles changed.
        if holes.iter().any(|&c| {
            let i = self.layers[0][self.origin_of(c)].index;
            i > 0 && self.on_river(self.placed[(i - 1) as usize].0)
        }) {
            for c in &mut self.layers[0] {
                c.flipped = false;
            }

            self.calculate_flow();
        }
    }

    /// The cells with a colour that nothing stands on.
    fn bare(&self, cells: impl Iterator<Item = usize>) -> Vec<usize> {
        cells.filter(|&c| self.ids[c] != 0 && self.layers[0][c].index == 0).collect()
    }
}

/// Repairs a map's placements after its images changed: `list` with only the placements at the changes replaced (see the module's
/// notes). `changed`: cells known to have another colour than when the list was made (their linked neighbours are chosen again even
/// where the tile on them still fits). The placements the images no longer allow are found without it; `shipped`: only at those cells (a
/// game's list stands as it is: one of `main_attila_map`'s shared geometries reaches onto a swamp, which its set does not allow).
pub fn repair<'a>(db: &'a TileDatabase, images: &MapImages, list: &TileList, changed: &[usize], shipped: bool) -> TileMapFill<'a> {
    let base = TileMapFill::new(db, images);
    let all = base.kept(list);
    let explicit = images.explicit_tiles.map(|t| base.explicit_lines(t)).unwrap_or_default();
    let mut by_place: std::collections::HashMap<(u32, u32), Vec<&Kept>> = std::collections::HashMap::new();
    for k in all.iter().filter(|k| !k.geometry) {
        by_place.entry((k.x, k.y)).or_default().push(k);
    }

    let stands = |e: &Explicit| by_place.get(&(e.x, e.y)).is_some_and(|v| v.iter().any(|k| e.is(k)));
    let missing: Vec<&Explicit> = explicit.iter().filter(|e| !stands(e)).collect();
    let is_explicit = |k: &Kept| !k.geometry && explicit.iter().any(|e| e.is(k));
    let mut taken = vec![false; base.ids.len()];
    for e in &missing {
        base.covered(e.tile, e.x, e.y, e.rotation).for_each(|c| taken[c] = true);
    }

    let linked = base.linked();
    let hit = |k: &Kept, cells: &[bool]| base.covered(k.tile, k.x, k.y, k.rotation).any(|c| cells[c]);
    let mut painted = vec![!shipped; base.ids.len()];
    changed.iter().for_each(|&c| painted[c] = true);
    let refused = |k: &Kept| hit(k, &painted) && !base.allowed(k) && !is_explicit(k);
    let mut gone: Vec<bool> = all.iter().map(|k| refused(k) || (!k.geometry && hit(k, &taken))).collect();
    let cells_of = |gone: &[bool]| -> Vec<usize> {
        all.iter().zip(gone).filter(|(_, g)| **g).flat_map(|(k, _)| base.covered(k.tile, k.x, k.y, k.rotation)).collect()
    };

    let mut holes: Vec<usize> = cells_of(&gone);
    holes.extend(changed);
    holes.extend((0..taken.len()).filter(|&c| taken[c]));
    let touched = !holes.is_empty();
    let seed = holes.iter().fold(0x1234_4332u32, |s, &c| (s ^ c as u32).wrapping_mul(0x0100_0193));
    let mut best: Option<(usize, TileMapFill)> = None;
    let mut wide = holes.clone();
    for ring in 0..=WIDER {
        // The linked tiles beside the holes; wider, every tile at the cells nothing fitted.
        if touched {
            let near = base.around(&wide, 1);
            for (g, k) in gone.iter_mut().zip(&all) {
                *g |= !k.geometry && (ring > 0 || linked[k.tile]) && !is_explicit(k) && hit(k, &near);
            }
        }

        holes.extend(cells_of(&gone));
        holes.sort_unstable();
        holes.dedup();
        let kept: Vec<Kept> = all.iter().zip(&gone).filter(|(_, g)| !**g).map(|(k, _)| *k).collect();
        let mut f = TileMapFill::new(db, images);
        f.fill_holes(&kept, &holes, &missing, seed);
        let bare = f.bare(holes.iter().copied());
        if best.as_ref().is_none_or(|(n, _)| bare.len() < *n) {
            best = Some((bare.len(), f));
        }

        if bare.is_empty() || !touched {
            break;
        }

        wide = bare;
    }

    let mut f = best.map_or_else(|| TileMapFill::new(db, images), |b| b.1);
    f.messages = f.bare(0..f.ids.len()).into_iter().map(|c| f.no_tile(c as u32 % f.w, c as u32 / f.w)).collect();
    f
}

#[cfg(test)]
#[path = "local_test.rs"]
mod tests;
