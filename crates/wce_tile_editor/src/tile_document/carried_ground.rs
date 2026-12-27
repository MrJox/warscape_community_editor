//! The shading of a decompiled Three Kingdoms tile's ground. The game lights it by the tile's `normal.dds`, which has more than the heights
//! tell (they are the reduced mesh's): the map stays while the heights are the game's, and where they were changed it gets what BOB's rule
//! makes of them, as the export does (docs/formats/three_kingdoms_terrain.md).

use std::sync::Arc;

use rayon::prelude::*;
use wce_formats::dds_decode::{Rgba8Image, dds_decode_mip};
use wce_scene::render_scene::{TerrainImage, TerrainMaterial};
use wce_tile::height_field::{HeightField, three_kingdoms_normal};

use super::{NORMAL_IDS, Tile, next_id};

/// Reads the heights a tile came with from its carried terrain files (a file's bytes by its name): samples a row, rows, metres
/// (`wce_tile_io::three_kingdoms::terrain_edit::carried_heights`).
pub type CarriedHeights = fn(&dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(usize, usize, Vec<f32>)>;

/// What a tile's edited ground is lit by (`Tile::light_edited_ground`).
#[derive(Default)]
pub(crate) struct EditedGround {
    /// The ground as the game has it, read with the tile's first material: none yet, or what there was.
    game: Option<Option<CarriedGround>>,

    /// The heights' version and the normal strength `normals` were made with.
    made_with: Option<((usize, u64), u64)>,

    /// The normal map and its id for the renderer; none while the heights are the game's.
    normals: Option<(u64, TerrainImage)>,
}

/// What the game has of a tile's ground: its heights and its normal map (over the tile with its border, as the project's height map).
struct CarriedGround {
    size: (usize, usize),
    heights: Vec<f32>,
    normals: Rgba8Image,
}

impl CarriedGround {
    /// The ground of the tile whose terrain files `read` gives; none without its heights or its normal map.
    fn read(read: &dyn Fn(&str) -> Option<Vec<u8>>, heights: CarriedHeights) -> Option<Self> {
        let normals = dds_decode_mip(&read("normal.dds")?, 0).ok().filter(|n| n.w > 0 && n.h > 0)?;
        let (w, h, heights) = heights(read)?;
        Some(Self { size: (w, h), heights, normals })
    }

    /// The normal map of the ground with the project's heights as they are now (its `normal_strength`), none while they are the game's.
    fn normals(&self, now: &HeightField, strength: f32) -> Option<TerrainImage> {
        // The tile's samples lie inside a border as wide on either side.
        let (w, h) = (now.width() as usize, now.height() as usize);
        let (own_w, own_h) = self.size;
        let (left, top) = ((w + 1).checked_sub(own_w)? / 2, (h + 1).checked_sub(own_h)? / 2);
        if left + own_w > w || top + own_h > h || self.heights.len() < own_w * own_h {
            return None;
        }

        // To 1 mm or a step of the range the project's are stored in, as the export takes them.
        let same = 0.001f32.max((now.scale() / 65535.0) as f32);
        let moved: Vec<bool> = (0..own_h)
            .into_par_iter()
            .flat_map_iter(|y| (0..own_w).map(move |x| (x, y)))
            .map(|(x, y)| (now.metres((left + x) as u32, (top + y) as u32) as f32 - self.heights[y * own_w + x]).abs() >= same)
            .collect();
        if !moved.contains(&true) {
            return None;
        }

        // A pixel's middle sample is the one before it (`kit_heights` of the export): it takes the samples two before to its own.
        let moved_at = |x: usize, y: usize| {
            let inside = (left..left + own_w).contains(&x) && (top..top + own_h).contains(&y);
            inside && moved[(y - top) * own_w + x - left]
        };
        let changed = |x: usize, y: usize| (y.saturating_sub(2)..=y).any(|j| (x.saturating_sub(2)..=x).any(|i| moved_at(i, j)));
        let sample = |x: isize, y: isize| {
            let before = |v: isize, n: usize| (v.clamp(0, n as isize - 1) - 1).max(0) as u32;
            now.metres(before(x, w), before(y, h)) as f32
        };
        let mut px = vec![0u8; w * h * 4];
        px.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *p = if changed(x, y) {
                    let [g, a] = three_kingdoms_normal(|dx, dy| sample(x as isize + dx, y as isize + dy), strength);
                    [255, g, 0, a]
                } else {
                    let n = &self.normals;
                    let game = n.at((x * n.w as usize / w) as u32, (y * n.h as usize / h) as u32);
                    std::array::from_fn(|k| game[k])
                };
            }
        });
        Some(TerrainImage { w: w as u32, h: h as u32, rgba: Some(Arc::new(px)) })
    }
}

impl Tile {
    /// Gives a Three Kingdoms tile's ground material the normal map of the heights as they are now, where they are not the game's any more.
    pub(super) fn light_edited_ground(&mut self, m: &mut TerrainMaterial) {
        let (Some(ground), Some(heights), Some(now)) = (&mut m.three_kingdoms, self.carried_heights, &self.project.height) else { return };
        let strength = self.project.info.normal_strength;
        let made_with = Some((now.version(), strength.to_bits()));
        let edited = &mut self.edited_ground;
        if edited.made_with != made_with {
            let dir = self.project.own_dir().join(super::view::TERRAIN_CARRIED_DIR);
            let game = edited.game.get_or_insert_with(|| CarriedGround::read(&|name| std::fs::read(dir.join(name)).ok(), heights));
            let normals = game.as_ref().and_then(|g| g.normals(now, strength as f32));
            edited.normals = normals.map(|image| (next_id(&NORMAL_IDS), image));
            edited.made_with = made_with;
        }

        if let Some((id, image)) = &edited.normals {
            // The pass takes the material's own normals where it has no file of the tile's.
            Arc::make_mut(ground).normal_dds = None;
            (m.normal, m.normal_id, m.normal_dirty) = (image.clone(), *id, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_shading_stays_where_the_heights_do() {
        // A tile of one cell of 4 samples: 5 x 5 samples in a map of 12 x 12, the game's map of one pixel no rule makes.
        let game = [9, 8, 7, 6];
        let ground = CarriedGround { size: (5, 5), heights: vec![10.0; 25], normals: Rgba8Image { w: 1, h: 1, px: game.to_vec() } };
        let mut now = HeightField::flat(12, 12, 10.0);
        assert!(ground.normals(&now, 2.0).is_none(), "the game's heights");

        now.begin_edit().unwrap();
        now.set_metres(1, 1, 50.0).unwrap();
        assert!(ground.normals(&now, 2.0).is_none(), "the border is not in the game");
        now.set_metres(6, 6, 11.0).unwrap();
        now.end_edit();
        let image = ground.normals(&now, 2.0).expect("raised in the middle");
        let px = image.rgba.unwrap();
        let at = |x: usize, y: usize| px[(y * 12 + x) * 4..][..4].to_vec();
        for y in 0..12 {
            for x in 0..12 {
                assert_eq!(at(x, y) == game, !((6..9).contains(&x) && (6..9).contains(&y)), "({x}, {y})");
            }
        }

        // The hill's top is flat, its sides turn away from it: x in alpha, z in green.
        assert_eq!(at(7, 7), [255, 127, 0, 127]);
        assert!(at(6, 7)[3] < 127 && at(8, 7)[3] > 127 && at(7, 6)[1] < 127 && at(7, 8)[1] > 127);

        assert!(now.undo());
        assert!(ground.normals(&now, 2.0).is_none(), "undone");
    }
}
