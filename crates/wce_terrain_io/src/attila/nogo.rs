//! The no-go map's file (`nogo.dds`): 32 bits a pixel (B, G, R, A), a pixel a cell. The kit's has mips, which nothing reads; Terry's
//! guide asks for none. An edit rewrites the pixels of the cells that changed, and their texels in the mips.

use wce_formats::image_containers::DdsFile;
use wce_terrain::Item;
use wce_terrain::cells::CellLayer;

use crate::{Result, file_error};

pub const FILE: &str = "nogo.dds";

/// The layer of a no-go map's file.
///
/// # Errors
///
/// Not a DDS of 32-bit B, G, R, A pixels, or a short one.
pub fn read(bytes: &[u8]) -> std::result::Result<CellLayer, String> {
    let d = plain(bytes)?;
    let mut px = d.payload[..d.width() as usize * d.height() as usize * 4].to_vec();
    px.as_chunks_mut::<4>().0.iter_mut().for_each(|c| c.swap(0, 2));
    CellLayer::from_pixels(d.width(), d.height(), 4, &px)
}

/// The file, when it is of the one kind read here.
fn plain(bytes: &[u8]) -> std::result::Result<DdsFile, String> {
    let d = DdsFile::parse(bytes).map_err(|e| e.0)?;
    if d.has_dx10 || d.fourcc() != 0 || d.bit_count() != 32 || d.header[22..25] != [0xff_0000, 0xff00, 0xff] {
        return Err("dds: not 32-bit B, G, R, A".to_owned());
    }

    let size = (d.width() as usize).checked_mul(d.height() as usize).and_then(|n| n.checked_mul(4));
    if size.is_none_or(|n| n == 0 || n > d.payload.len()) {
        return Err("dds: no pixels, or too few".to_owned());
    }

    Ok(d)
}

/// The layer's file: the one it was read from but for what changed, or a new one without mips.
///
/// # Errors
///
/// The file it was read from can't be read any more.
pub fn bytes(item: &Item<CellLayer>) -> Result<Vec<u8>> {
    let was = item.origin.bytes()?;
    if !item.edited() {
        return Ok(was.to_vec());
    }

    let l = item.get();
    let (w, h) = (l.width(), l.height());
    let pixel = |i: u16| {
        let [r, g, b, a] = l.palette()[usize::from(i)];
        [b, g, r, a]
    };
    if was.is_empty() {
        return Ok(file(w, h, l.cells().iter().map(|&i| pixel(i))));
    }

    let mut d = plain(&was).map_err(|e| file_error(&item.path, e))?;
    if (d.width(), d.height()) != (w, h) {
        return Err(file_error(&item.path, "the image's size changed"));
    }

    let mut changed = vec![false; l.cells().len()];
    for ((px, &i), c) in d.payload.as_chunks_mut::<4>().0.iter_mut().zip(l.cells()).zip(&mut changed) {
        *c = *px != pixel(i);
        *px = pixel(i);
    }

    // Each mip follows the one above it, where that changed.
    let (mut above, mut size) = (0, (w as usize, h as usize));
    for _ in 1..d.mip_count() {
        let (at, next) = (above + size.0 * size.1 * 4, ((size.0 / 2).max(1), (size.1 / 2).max(1)));
        if at + next.0 * next.1 * 4 > d.payload.len() || !changed.contains(&true) {
            break;
        }

        let mut touched = vec![false; next.0 * next.1];
        for i in changed.iter().enumerate().filter(|c| *c.1).map(|c| c.0) {
            let (x, y) = ((i % size.0 / 2).min(next.0 - 1), (i / size.0 / 2).min(next.1 - 1));
            touched[y * next.0 + x] = true;
        }

        for i in touched.iter().enumerate().filter(|t| *t.1).map(|t| t.0) {
            let (x, y) = (i % next.0 * 2, i / next.0 * 2);
            let four =
                [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].map(|(x, y)| above + (y.min(size.1 - 1) * size.0 + x.min(size.0 - 1)) * 4);
            for k in 0..4 {
                let sum: u32 = four.iter().map(|o| u32::from(d.payload[o + k])).sum();
                d.payload[at + i * 4 + k] = ((sum + 2) / 4) as u8;
            }
        }

        (above, size, changed) = (at, next, touched);
    }

    Ok(d.write())
}

/// A new file laid out as the kit's, without mips, of pixels as they are in it (B, G, R, A).
pub(super) fn file(w: u32, h: u32, pixels: impl Iterator<Item = [u8; 4]>) -> Vec<u8> {
    let mut v = [0u32; 31];
    v[0] = 124;
    v[1] = 0x100f;
    v[2] = h;
    v[3] = w;
    v[4] = w * 4;
    v[18] = 32;
    v[19] = 0x41;
    v[21] = 32;
    v[22] = 0xff_0000;
    v[23] = 0xff00;
    v[24] = 0xff;
    v[25] = 0xff00_0000;
    v[26] = 0x1000;
    DdsFile { header: v, payload: pixels.flatten().collect(), ..Default::default() }.write()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wce_terrain::nogo::Allowed;
    use wce_tile_model::Blob;

    use super::*;

    fn item(bytes: &[u8]) -> Item<CellLayer> {
        Item::new(FILE, read(bytes).expect("a no-go map"), Blob::Bytes(Arc::from(bytes)))
    }

    /// 5 x 3 cells with mips of 2 x 1 and 1 x 1, and two bytes more.
    fn with_mips() -> Vec<u8> {
        let px = |n: u8| [n, 139, 0, if n % 2 == 0 { 255 } else { 0 }];
        let mut b = file(5, 3, (0..15).map(px));
        b[28] = 3;
        b.extend([7; 12]);
        b.extend([1, 2]);
        b
    }

    #[test]
    fn an_edit_changes_only_its_pixels() {
        let was = with_mips();
        let mut it = item(&was);
        assert_eq!(it.get().colour(3, 0), [0, 139, 3, 0]);
        it.edit();
        assert_eq!(bytes(&it).unwrap(), was, "nothing painted");
        it.edit().paint(3, 0, Allowed::Nothing.colour());
        let now = bytes(&it).unwrap();
        let other: Vec<usize> = (0..was.len()).filter(|&i| was[i] != now[i]).map(|i| (i - 128) / 4).collect();
        assert_eq!(now.len(), was.len());
        // The cell, its texel in the first mip (the second of two), and the last mip.
        assert!(other.iter().all(|i| [3, 16, 17].contains(i)), "{other:?}");
        assert_eq!(now[128 + 12..128 + 16], [0, 0, 255, 255]);
        assert_eq!(item(&now).get().colour(3, 0), Allowed::Nothing.colour());
    }

    #[test]
    fn a_new_one_has_no_mips() {
        let mut it = Item::new(FILE, CellLayer::filled(4, 2, true, Allowed::Sea.colour()), Blob::Bytes(Arc::from(&[][..])));
        it.edit();
        let b = bytes(&it).unwrap();
        assert_eq!((b.len(), &b[128..132]), (128 + 32, &[185, 139, 0, 255][..]));
        assert_eq!(read(&b).unwrap().colour(3, 1), Allowed::Sea.colour());
    }

    #[test]
    fn other_kinds_are_not_read() {
        let mut b = with_mips();
        b[88] = 24;
        assert!(read(&b).is_err());
        assert!(read(&with_mips()[..150]).is_err());
    }
}
