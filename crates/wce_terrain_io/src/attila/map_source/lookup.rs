//! The campaign maps' lookup images (`<campaign>_lookup.tga`, `<campaign>_lookup_minimap.tga`): which region is where, a palette colour
//! each (the db's `regions` colours). The game's are drawn by hand to sizes of their own, so a changed map's are its old ones with the
//! pixels of the changed hexes painted again.
//!
//! A TGA of type 1: the header's 18 bytes, the id, a 24-bit BGR palette of 256, 8 bits a pixel from the south-west, the footer.

use std::collections::HashMap;

use super::ground::Ground;
use super::map_hex::MapHex;

const HEADER: usize = 18;

/// Where things are in an image.
struct Image {
    palette: usize,
    pixels: usize,
    width: usize,
    height: usize,
}

impl Image {
    fn read(tga: &[u8]) -> Result<Self, String> {
        let not = || "the lookup image is not an uncompressed TGA of 256 colours".to_owned();
        let head = tga.get(..HEADER).ok_or_else(not)?;
        let u16_at = |i: usize| usize::from(u16::from_le_bytes([head[i], head[i + 1]]));
        if head[1..3] != [1, 1] || u16_at(3) != 0 || u16_at(5) != 256 || head[7] != 24 || head[16] != 8 || head[17] & 0x30 != 0 {
            return Err(not());
        }

        let palette = HEADER + usize::from(head[0]);
        let i = Self { palette, pixels: palette + 256 * 3, width: u16_at(12), height: u16_at(14) };
        if tga.len() < i.pixels + i.width * i.height { Err(not()) } else { Ok(i) }
    }

    /// The hex under a pixel.
    fn hex(&self, pixel: usize, m: &MapHex) -> usize {
        let (x, y) = (pixel % self.width, pixel / self.width);
        y * m.height as usize / self.height * m.width as usize + x * m.width as usize / self.width
    }
}

/// An image of the map before a change, repainted for the one after it.
///
/// # Errors
///
/// Not such an image, a hex without a region, or more regions than its 256 colours.
pub fn repaint(tga: &[u8], before: &MapHex, after: &MapHex) -> Result<Vec<u8>, String> {
    let image = Image::read(tga)?;
    let (old, new) = (Ground::new(before)?, Ground::new(after)?);
    if (before.width, before.height) != (after.width, after.height) {
        return Err("the map changed its size".to_owned());
    }

    // Each region's colour: the one most of its pixels have.
    let mut counts: HashMap<(u32, u8), usize> = HashMap::new();
    let pixels = &tga[image.pixels..image.pixels + image.width * image.height];
    let mut used = [false; 256];
    for (i, &c) in pixels.iter().enumerate() {
        *counts.entry((old.regions[image.hex(i, before)], c)).or_default() += 1;
        used[usize::from(c)] = true;
    }
    let names: Vec<&String> = before.regions().collect();
    let mut best: HashMap<&String, (usize, u8)> = HashMap::new();
    for ((region, c), n) in counts {
        let b = best.entry(names[region as usize]).or_default();
        *b = (*b).max((n, c));
    }

    let mut out = tga.to_vec();
    let colours = after.land_colours.iter().chain(&after.sea_colours);
    let mut index = Vec::with_capacity(after.region_count());
    for (name, colour) in after.regions().zip(colours.map(Some).chain(std::iter::repeat(None))) {
        let c = match best.get(name) {
            Some(b) => b.1,
            None => {
                let free =
                    (0..=255u8).rev().find(|&c| !used[usize::from(c)]).ok_or("the lookup image has no colour left for a new region")?;
                used[usize::from(free)] = true;
                let at = image.palette + usize::from(free) * 3;
                out[at..at + 3].copy_from_slice(&colour.copied().unwrap_or_default().to_le_bytes()[..3]);
                free
            }
        };
        index.push(c);
    }

    let now: Vec<&String> = after.regions().collect();
    for i in 0..pixels.len() {
        let h = image.hex(i, before);
        if names[old.regions[h] as usize] != now[new.regions[h] as usize] {
            out[image.pixels + i] = index[new.regions[h] as usize];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::map_hex::Cell;
    use super::*;

    #[test]
    fn only_the_changed_hexes_are_painted_again() {
        let mut before = MapHex { width: 4, height: 2, land_regions: vec!["a".into(), "b".into()], ..MapHex::default() };
        before.cells = vec![Cell::default(); 8];
        before.cells.iter_mut().enumerate().for_each(|(i, c)| c.set_region(Some(u32::from(i % 4 > 1))));
        let mut tga = vec![0u8; HEADER + 768 + 32];
        tga[1..3].copy_from_slice(&[1, 1]);
        (tga[6], tga[7], tga[12], tga[14], tga[16]) = (1, 24, 8, 4, 8);
        for i in 0..32 {
            tga[HEADER + 768 + i] = if i % 8 > 3 { 9 } else { 5 };
        }
        tga.extend(b"footer");
        assert_eq!(repaint(&tga, &before, &before).as_ref(), Ok(&tga));

        // The hex at 1, 0 goes to b, and one to a new region.
        let mut after = before.clone();
        after.land_regions.push("c".into());
        after.land_colours = vec![0, 0, 0x0011_2233];
        after.cells[1].set_region(Some(1));
        after.cells[4].set_region(Some(2));
        let out = repaint(&tga, &before, &after).unwrap();
        let px = &out[HEADER + 768..];
        assert_eq!(&px[..8], [5, 5, 9, 9, 9, 9, 9, 9]);
        assert_eq!(&px[16..24], [255, 255, 5, 5, 9, 9, 9, 9]);
        assert_eq!(out[HEADER + 765..HEADER + 768], [0x33, 0x22, 0x11]);
        assert!(out.ends_with(b"footer"));
    }
}
