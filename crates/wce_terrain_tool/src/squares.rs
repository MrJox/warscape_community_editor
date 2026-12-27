//! Things by where they are, in squares of the map: those near a place are found without looking at the others, and one that moves,
//! comes or goes is one square's business.

use std::collections::HashMap;

use wce_foundation::id_hash::IdMap;

pub struct Squares {
    side: f64,
    at: IdMap<u64, [f64; 2]>,
    squares: HashMap<(i32, i32), Vec<u64>>,
}

impl Squares {
    /// None yet, in squares of a side (the unit of the places it is given).
    pub fn new(side: f64) -> Self {
        Self { side: side.max(1e-6), at: IdMap::default(), squares: HashMap::new() }
    }

    fn square(&self, at: [f64; 2]) -> (i32, i32) {
        ((at[0] / self.side).floor() as i32, (at[1] / self.side).floor() as i32)
    }

    /// Puts one at a place, from where it was if it was there.
    pub fn put(&mut self, id: u64, at: [f64; 2]) {
        let to = self.square(at);
        if let Some(was) = self.at.insert(id, at) {
            let from = self.square(was);
            if from == to {
                return;
            }
            self.leave(id, from);
        }
        self.squares.entry(to).or_default().push(id);
    }

    pub fn take(&mut self, id: u64) {
        if let Some(was) = self.at.remove(&id) {
            self.leave(id, self.square(was));
        }
    }

    fn leave(&mut self, id: u64, square: (i32, i32)) {
        if let Some(ids) = self.squares.get_mut(&square) {
            ids.retain(|x| *x != id);
            if ids.is_empty() {
                self.squares.remove(&square);
            }
        }
    }

    /// Whether one is within `r` of a place.
    pub fn is_near(&self, id: u64, at: [f64; 2], r: f64) -> bool {
        self.at.get(&id).is_some_and(|p| (p[0] - at[0]).hypot(p[1] - at[1]) <= r)
    }

    /// Those within `r` of a place, in no order.
    pub fn near(&self, at: [f64; 2], r: f64) -> Vec<u64> {
        let ((x0, y0), (x1, y1)) = (self.square([at[0] - r, at[1] - r]), self.square([at[0] + r, at[1] + r]));
        let across = (i64::from(x1) - i64::from(x0) + 1) * (i64::from(y1) - i64::from(y0) + 1);
        let mut out = vec![];
        let mut look = |ids: &Vec<u64>| out.extend(ids.iter().copied().filter(|&id| self.is_near(id, at, r)));
        if across > self.squares.len() as i64 {
            // Fewer squares have something than the disc covers.
            let inside = |s: &(i32, i32)| (x0..=x1).contains(&s.0) && (y0..=y1).contains(&s.1);
            self.squares.iter().filter(|(s, _)| inside(s)).for_each(|(_, ids)| look(ids));
        } else {
            (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).filter_map(|s| self.squares.get(&s)).for_each(look);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_is_what_a_walk_over_all_finds() {
        let mut s = Squares::new(10.0);
        let mut all: HashMap<u64, [f64; 2]> = HashMap::new();
        let mut n = 7u64;
        let mut chance = |to: f64| {
            n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (n >> 33) as f64 / (1u64 << 31) as f64 * to
        };
        for step in 0..2000 {
            let id = chance(300.0) as u64;
            if step % 5 == 4 {
                s.take(id);
                all.remove(&id);
            } else {
                let at = [chance(400.0) - 200.0, chance(400.0) - 200.0];
                s.put(id, at);
                all.insert(id, at);
            }
            if step % 50 == 0 {
                let (at, r) = ([chance(300.0) - 150.0, chance(300.0) - 150.0], chance(120.0));
                let mut found = s.near(at, r);
                found.sort_unstable();
                let mut walked: Vec<u64> = all.iter().filter(|(_, p)| (p[0] - at[0]).hypot(p[1] - at[1]) <= r).map(|(id, _)| *id).collect();
                walked.sort_unstable();
                assert_eq!(found, walked);
            }
        }
    }
}
