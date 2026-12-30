//! The minimap of a battle launched at a place of a map. A settlement's is a picture in its tile's folder, north up as the tile was made.
//! The game turns it with the tile only in a battle the campaign makes, not in one started from a battle XML (docs/re/battle_maps.md,
//! "Radar"), so the launch carries the pictures of the turned tiles already turned.

use image::{DynamicImage, ImageFormat, codecs::jpeg::JpegEncoder};
use wce_tile::battle_map::context::PlacedMap;
use wce_vfs::files::Files;

/// The ground the game loads around a battle's place, in cells to each side.
const REACH: i32 = 4;

/// The pictures to ship (path in the packs, bytes) for a battle at `cell`, and those that don't read. `upgraded`: a placement's cells and
/// the tile the battle has there instead.
pub(crate) fn turned(
    files: &dyn Files,
    map: &PlacedMap,
    cell: (i32, i32),
    upgraded: Option<&([i32; 4], String)>,
) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let (mut out, mut bad) = (vec![], vec![]);
    let area = [cell.0 - REACH, cell.1 - REACH, cell.0 + REACH, cell.1 + REACH];
    for i in map.in_rect(area) {
        let p = &map.placements[i];
        let tile = upgraded.filter(|u| u.0 == p.rect()).map_or_else(|| format!("{}/{}", p.location, p.variation), |u| u.1.clone());
        let path = wce_vfs::normalize(&format!("{tile}/loading_screen_radar.jpg"));
        if out.iter().any(|(known, _)| *known == path) || !files.exists(&path) {
            continue;
        }

        match files.read(&path).and_then(|b| turn(&b, p.rotation)) {
            Ok(Some(b)) => out.push((path, b)),
            Ok(None) => {}
            Err(e) => bad.push(format!("{path}: {e}")),
        }
    }

    (out, bad)
}

/// A picture turned as its tile is (`BATTLE_TILE_ROTATION`: 0x20, 0x40 and 0x80 a quarter turn clockwise each time); none when it isn't.
fn turn(jpeg: &[u8], rotation: u16) -> Result<Option<Vec<u8>>, String> {
    let turned = |f: fn(&DynamicImage) -> DynamicImage| -> Result<Option<Vec<u8>>, String> {
        let img = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg).map_err(|e| e.to_string())?;
        let mut out = vec![];
        f(&DynamicImage::ImageRgb8(img.to_rgb8()))
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, 95))
            .map_err(|e| e.to_string())?;
        Ok(Some(out))
    };

    match rotation {
        0x20 => turned(DynamicImage::rotate90),
        0x40 => turned(DynamicImage::rotate180),
        0x80 => turned(DynamicImage::rotate270),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with one white corner, turned, has it where `rotate_in_tile_space` puts that corner's cell.
    #[test]
    fn turns_as_the_tile_does() {
        let mut img = image::RgbImage::new(64, 64);
        for (x, y, p) in img.enumerate_pixels_mut() {
            if x < 32 && y < 32 {
                *p = image::Rgb([255; 3]);
            }
        }

        let mut jpeg = vec![];
        DynamicImage::ImageRgb8(img).write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 95)).unwrap();
        assert!(turn(&jpeg, 0x10).unwrap().is_none());
        for rotation in [0x20, 0x40, 0x80] {
            let out = turn(&jpeg, rotation).unwrap().expect("turned");
            let out = image::load_from_memory_with_format(&out, ImageFormat::Jpeg).unwrap().to_rgb8();
            let (x, y) = wce_tile::battle_map::fill::rotate_in_tile_space(2, 2, rotation, 0, 0);
            for (cx, cy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let white = out.get_pixel(cx * 32 + 16, cy * 32 + 16)[0] > 128;
                assert_eq!(white, (cx as i32, cy as i32) == (x, y), "rotation {rotation:#x}, corner {cx}, {cy}");
            }
        }
    }
}
