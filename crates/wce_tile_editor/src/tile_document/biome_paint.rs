//! Painting a biome with a soft brush (docs/plans/biome_painting.md): the stroke's strength (`wce_tile::biome_mask`) shows as it is painted,
//! its plants and textures made off the editor's thread for the blocks it reached, and becomes the area's when it ends: one undo entry.
//! An area's contents can also be made objects of the tile, to be edited by hand.

use std::collections::BTreeMap;

use wce_foundation::math::Float3;
use wce_tile::biome_mask::{Brush, MASK_ATTR, OBJECTS_ATTR, Spray, StrengthMask};
use wce_tile::biomes::{AREA_TYPE, BIOME_ATTR, SEED_ATTR};

use super::biomes::{BiomeArea, Strength};
use super::generated::LIVE_ELEM;
use super::{Create, Tile, TileDocument};

/// The narrowest fringe softening a polygon's edge gives it, metres.
const SOFT_FRINGE: f32 = 6.0;

impl Tile {
    /// What a stroke on a biome area starts from: the strength it was painted with, or its polygon's. None: no biome area.
    #[must_use]
    pub fn biome_strength(&self, elem: usize) -> Option<StrengthMask> {
        let a = self.biome_areas().into_iter().find(|a| a.elem == elem)?;
        Some(match a.strength {
            Some(s) => (*s.mask).clone(),
            None => StrengthMask::from_polygon(&a.points, self.biome_named(&a.biome).map_or(0.0, |b| b.edge), 0.0),
        })
    }
}

impl TileDocument {
    /// The stroke under way as it is so far: `mask` the strength of `area`, or of a new area of `biome` with `seed`. It shows until
    /// [`Self::end_biome_live`], and nothing of it is the tile's.
    pub fn show_biome_live(&mut self, area: Option<usize>, biome: &str, seed: u64, mask: &StrengthMask) {
        let t = self.tile_mut();
        let strength = Some(Strength::new(mask.trimmed()));
        t.biome_live = match (t.biome_live.take(), area) {
            (Some(live), _) => Some(BiomeArea { strength, ..live }),
            (None, Some(e)) => t.biome_areas().into_iter().find(|a| a.elem == e).map(|a| BiomeArea { strength, ..a }),
            (None, None) => Some(BiomeArea { elem: LIVE_ELEM, biome: biome.to_owned(), seed, points: vec![], strength, objects: false }),
        };
        t.biome_live_changes += 1;
    }

    /// The stroke under way is over: put into the tile ([`Self::paint_biome`]) just before, or dropped.
    pub fn end_biome_live(&mut self) {
        let t = self.tile_mut();
        t.biome_ground = Default::default();
        if t.biome_live.take().is_some() {
            t.biome_live_changes += 1;
        }
    }

    /// `mask` made the strength of the biome area `area`, or (none) of a new area with `attrs` in the layer `into`: its outline runs round
    /// it, a part of its own in each piece of it. One undo entry; the areas after it (none: nothing was left).
    ///
    /// # Errors
    ///
    /// No such area, nothing to make, or the scene's edit failed.
    pub fn paint_biome(
        &mut self,
        area: Option<usize>,
        into: usize,
        attrs: &BTreeMap<String, String>,
        mask: &StrengthMask,
    ) -> Result<Vec<usize>, String> {
        let pieces = mask.pieces();
        let texts = pieces.iter().map(|(outline, m)| m.encode(outline)).collect::<Vec<_>>();
        if let Some(e) = area {
            let was = self.tile().biome_areas().into_iter().find(|a| a.elem == e).ok_or("not a biome area")?;
            // Nothing painted: nothing to undo.
            if was.strength.is_some_and(|s| s.mask.to_density().trimmed() == mask.trimmed()) {
                return Ok(vec![e]);
            }

            let outlines = pieces.into_iter().map(|p| p.0).collect::<Vec<_>>();
            return self.set_area_pieces(e, &outlines, &texts, "Paint biome");
        }

        let (outline, _) = pieces.first().ok_or("the stroke makes no area")?;
        let t = self.tile();
        let points = outline.iter().map(|&(x, z)| Float3::new(x, t.terrain_height(x, z), z)).collect();
        let mut attrs = attrs.clone();
        attrs.insert(MASK_ATTR.to_owned(), texts[0].clone());
        self.create_with(AREA_TYPE, into, &Create::Line(points), "", &attrs).map(|e| vec![e])
    }

    /// A whole stroke (`dabs`: its way, world metres; at an even pace, a radius in the time the brush gives its strength once) on `area`, or (none) making an area of `biome`: [`Self::paint_biome`].
    ///
    /// # Errors
    ///
    /// As [`Self::paint_biome`].
    pub fn biome_stroke(
        &mut self,
        area: Option<usize>,
        into: usize,
        biome: &str,
        dabs: &[(f32, f32)],
        brush: &Brush,
    ) -> Result<Vec<usize>, String> {
        let mut spray = Spray::new(&match area {
            Some(e) => self.tile().biome_strength(e).ok_or("not a biome area")?,
            None => StrengthMask::default(),
        });
        let mut last = dabs.first().copied();
        for &at in dabs {
            let from = last.unwrap_or(at);
            let amount = if from == at { 1.0 } else { (at.0 - from.0).hypot(at.1 - from.1) / brush.radius.max(0.1) };
            spray.paint(from, at, brush, amount);
            last = Some(at);
        }

        let attrs = [(BIOME_ATTR, biome), (SEED_ATTR, &dabs.len().to_string()), ("name", biome)];
        let attrs = attrs.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        self.paint_biome(area, into, &attrs, spray.mask())
    }

    /// An area drawn as a polygon made a painted one whose edge thins out past it (one undo entry). Its middle stays as it is.
    ///
    /// # Errors
    ///
    /// No biome area, one painted already, or the scene's edit failed.
    pub fn soften_biome_edge(&mut self, elem: usize) -> Result<usize, String> {
        let t = self.tile();
        let a = t.biome_areas().into_iter().find(|a| a.elem == elem).ok_or("not a biome area")?;
        if a.strength.is_some() {
            return Err("its edge is soft already".to_owned());
        }

        let edge = t.biome_named(&a.biome).map_or(0.0, |b| b.edge);
        let mask = StrengthMask::from_polygon(&a.points, edge, (edge * 0.75).max(SOFT_FRINGE));
        let outlines = self.paint_biome(Some(elem), 0, &BTreeMap::new(), &mask)?;
        outlines.first().copied().ok_or_else(|| "nothing is left of it".to_owned())
    }

    /// An area's trees, plants and rocks made objects of the tile, in a new layer of the biome's name: from then on they are edited one by
    /// one, and nothing is generated in the area. The area stays, for its textures and to keep the game's own trees out. One undo entry;
    /// the layer and how many there are.
    ///
    /// # Errors
    ///
    /// No biome area, its contents made objects already, nothing in it, or the scene's edit failed.
    pub fn biome_to_objects(&mut self, elem: usize) -> Result<(usize, usize), String> {
        let a = self.tile().biome_areas().into_iter().find(|a| a.elem == elem).ok_or("not a biome area")?;
        if a.objects {
            return Err("its contents are objects already".to_owned());
        }

        self.end_stroke();
        self.finish_biomes();
        let texts = self.tile().biome_items().filter(|i| i.area == elem).map(|i| i.text.clone()).collect::<Vec<_>>();
        if texts.is_empty() {
            return Err("nothing grows in it".to_owned());
        }

        let rome2 = self.tile().is_rome2();
        let mark = self.begin()?;
        let made = (|| -> Result<usize, String> {
            let sc = self.tscene_mut();
            // First: the elements after the new layer are renumbered.
            sc.set_attr(elem, OBJECTS_ATTR, "1");
            let layer = sc.add_layer(sc.scene_graph(), &a.biome)?;
            sc.insert_elements_text(layer, &texts)?;
            if rome2 {
                wce_tile::new_instances::rome2_burn_amounts(sc, layer);
            }

            Ok(layer)
        })();
        let layer = match made {
            Ok(l) => l,
            Err(err) => return self.rolled_back(mark, err),
        };

        self.push_splice("Biome to objects".to_owned(), mark, vec![], vec![super::item_of(layer)]);
        Ok((layer, texts.len()))
    }
}
