//! Three Kingdoms' DXT5 textures, a battle tile's blend maps and its `normal.dds`: as Attila's BOB writes its own ([`dds_dxt5`]: the header,
//! the levels, the codec). Three Kingdoms' BOB has a later build of the codec, whose colour search comes to another result on a few blocks
//! (SSE against x87 arithmetic).

use wce_formats::dds_decode::{dds_decode_mip, dds_info};

use crate::attila::ati_dxt::compress_dxt5;
use crate::attila::bob_tile::{dds_dxt5, half};

/// A DXT5 DDS whose pixels were edited (`bgra`, all of the first level's), as [`dds_dxt5`]'s file but for what the edit left alone: a block
/// is compressed again only where one of its pixels, on its level, differs from what the file has there, and the other pixels of such a
/// block are the file's. So a block nobody touched keeps its bytes, which the codec would not give for its own pixels again. None when no
/// pixel changed.
pub fn dds_dxt5_edited(file: &[u8], bgra: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let info = dds_info(file);
    if info.format != "DXT5" || (info.width as usize, info.height as usize) != (w, h) {
        return Some(dds_dxt5(bgra, w, h));
    }

    let mut out = file.to_vec();
    let mut at = info.data_offset;
    let (mut level, mut lw, mut lh) = (bgra.to_vec(), w, h);
    let mut changed: Vec<bool> = vec![];
    for mip in 0..info.mips {
        let Ok(was) = dds_decode_mip(file, mip) else { break };
        let was = was.px.as_chunks::<4>().0.iter().map(|c| [c[2], c[1], c[0], c[3]]);
        if mip == 0 {
            changed = level.as_chunks::<4>().0.iter().zip(was).map(|(now, was)| *now != was).collect();
            if !changed.contains(&true) {
                return None;
            }
        } else {
            // the pixels over a changed one: the average of the level above, the others the file's
            let (uw, uh, above) = (lw, lh, changed);
            (level, lw, lh) = half(&level, uw, uh);
            let over = |i: usize| {
                let (x, y) = (2 * (i % lw), 2 * (i / lw));
                [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].iter().any(|&(x, y)| above[y.min(uh - 1) * uw + x.min(uw - 1)])
            };
            changed = (0..lw * lh).map(over).collect();
            for ((now, was), _) in level.as_chunks_mut::<4>().0.iter_mut().zip(was).zip(&changed).filter(|(_, changed)| !**changed) {
                *now = was;
            }
        }

        let blocks = compress_dxt5(&level, lw, lh);
        let across = lw.div_ceil(4);
        for (k, block) in blocks.as_chunks::<16>().0.iter().enumerate() {
            let (x, y) = (4 * (k % across), 4 * (k / across));
            if (y..(y + 4).min(lh)).any(|y| changed[y * lw + x..y * lw + (x + 4).min(lw)].contains(&true)) {
                out[at + 16 * k..at + 16 * k + 16].copy_from_slice(block);
            }
        }

        at += 16 * across * lh.div_ceil(4);
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_compresses_only_the_blocks_it_touched() {
        let (w, h) = (64usize, 32usize);
        // uneven weights: the codec does not give the same blocks for what it made
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(214_013).wrapping_add(2_531_011);
            (seed >> 16) as u8
        };
        let file = dds_dxt5(&(0..w * h * 4).map(|_| next()).collect::<Vec<_>>(), w, h);
        let mut bgra: Vec<u8> =
            dds_decode_mip(&file, 0).unwrap().px.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0], c[3]]).collect();
        assert_ne!(dds_dxt5(&bgra, w, h), file, "compressed whole, an unpainted file changes");
        assert!(dds_dxt5_edited(&file, &bgra, w, h).is_none(), "nothing painted");

        assert_eq!(dds_info(&file).mips, 6, "the levels go by the longer side, as in the game's tiles");

        // one pixel, in the block (2, 1) of the first level
        let at = (5 * w + 9) * 4;
        bgra[at] = bgra[at].wrapping_add(128);
        let edited = dds_dxt5_edited(&file, &bgra, w, h).unwrap();
        assert_eq!(edited.len(), file.len());
        let changed: Vec<usize> = (0..file.len()).filter(|&i| file[i] != edited[i]).map(|i| (i - 128) / 16).collect();
        // the levels: 16 x 8 blocks, 8 x 4, 4 x 2, 2 x 1, 1 (4 x 2 pixels), 1 (2 x 1)
        let mine = [16 + 2, 128 + 1, 160, 168, 170, 171];
        assert!(changed.contains(&mine[0]) && changed.iter().all(|b| mine.contains(b)), "{changed:?}");
        let now = dds_decode_mip(&edited, 0).unwrap();
        assert!(now.px[at + 2].abs_diff(bgra[at]) < 64, "the painted pixel is there");
    }
}
