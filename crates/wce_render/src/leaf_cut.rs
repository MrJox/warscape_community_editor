//! The cut of the leaves near the camera that some mods' leaf shaders make, taken out of a shader's code.
//!
//! The Dawnless Days' movie pack replaces every `rigidleaf` pixel shader with one that starts by letting go of each pixel nearer to the
//! camera than 1000 (`sqrt r, r; lt r, r, 1000; discard_nz r`). No other pass draws those leaves, so the trees near the camera are bare.
//! For [`crate::renderer::RenderSettings::near_leaves`] the comparison's distance becomes 0, which nothing is nearer than; the rest of the
//! mod's shader stays as it is.

use md5::block_api::compress;

const OP_CUSTOM_DATA: u32 = 53;
const OP_DISCARD: u32 = 13;
const OP_LT: u32 = 49;
const OP_SQRT: u32 = 75;

/// The discard's test is "not zero".
const TEST_NZ: u32 = 1 << 18;

/// The operand token of a single 32 bit immediate.
const IMMEDIATE: u32 = 0x4001;

/// Where the checksum's bytes end: it covers what follows.
const HASHED_FROM: usize = 20;

fn dword(code: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(code.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The byte offset of the distance under which a shader discards its pixels, if it does.
fn cut_at(code: &[u8]) -> Option<usize> {
    if code.get(..4)? != b"DXBC" {
        return None;
    }

    let program = (0..dword(code, 28)? as usize)
        .filter_map(|i| Some(dword(code, 32 + 4 * i)? as usize))
        .find(|&at| matches!(code.get(at..at + 4), Some(b"SHEX" | b"SHDR")))?;

    // The chunk's tag and size, then the program's version and its length in dwords from the version on.
    let start = program + 8;
    let end = start + 4 * dword(code, start + 4)? as usize;
    let mut at = start + 8;
    let mut last: [Option<usize>; 2] = [None, None];
    while at < end {
        let token = dword(code, at)?;
        let op = token & 0x7ff;
        let len = if op == OP_CUSTOM_DATA { dword(code, at + 4)? } else { (token >> 24) & 0x7f } as usize;
        if len == 0 {
            return None;
        }

        if op == OP_DISCARD
            && token & TEST_NZ != 0
            && let [Some(sqrt), Some(lt)] = last
            && dword(code, sqrt)? & 0x7ff == OP_SQRT
            && dword(code, lt)? & 0x7ff == OP_LT
            && at - lt == 7 * 4
            && dword(code, lt + 5 * 4)? == IMMEDIATE
            && dword(code, sqrt + 2 * 4)? == dword(code, lt + 4 * 4)?
            && dword(code, lt + 2 * 4)? == dword(code, at + 2 * 4)?
        {
            return Some(lt + 6 * 4);
        }

        last = [last[1], Some(at)];
        at += 4 * len;
    }

    None
}

/// A shader's code without its cut of the pixels near the camera; `None` if it has none.
pub(crate) fn without_cut(code: &[u8]) -> Option<Vec<u8>> {
    let at = cut_at(code)?;
    let mut out = code.to_vec();
    out[at..at + 4].copy_from_slice(&0f32.to_le_bytes());
    let sum = checksum(&out[HASHED_FROM..]);
    out[4..HASHED_FROM].copy_from_slice(&sum);
    Some(out)
}

/// The checksum of a DXBC container (Direct3D refuses one with another): MD5 with a padding of its own, the length at both ends of the last
/// block.
fn checksum(data: &[u8]) -> [u8; 16] {
    let bits = (data.len() as u32).wrapping_mul(8);
    let tail_bits = (bits >> 2) | 1;
    let (blocks, rest) = data.as_chunks::<64>();
    let mut state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    compress(&mut state, blocks);

    let mut last = [0; 64];
    if rest.len() >= 56 {
        let mut full = [0; 64];
        full[..rest.len()].copy_from_slice(rest);
        full[rest.len()] = 0x80;
        compress(&mut state, &[full]);
    } else {
        last[4..4 + rest.len()].copy_from_slice(rest);
        last[4 + rest.len()] = 0x80;
    }

    last[..4].copy_from_slice(&bits.to_le_bytes());
    last[60..].copy_from_slice(&tail_bits.to_le_bytes());
    compress(&mut state, &[last]);

    let mut out = [0; 16];
    for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *o = s.to_le_bytes();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container with one program: `sqrt r0.x, r0.x; lt r0.x, r0.x, 1000; discard_nz r<discarded>.x; ret`.
    fn container(discarded: u32) -> Vec<u8> {
        let (dst, src) = (0x0010_0012, 0x0010_000a);
        let ops = [
            [OP_SQRT | 5 << 24, dst, 0, src, 0].as_slice(),
            &[OP_LT | 7 << 24, dst, 0, src, 0, IMMEDIATE, 1000f32.to_bits()],
            &[OP_DISCARD | TEST_NZ | 3 << 24, src, discarded],
            &[62 | 1 << 24],
        ]
        .concat();
        let len = ops.len() as u32 + 2;
        let head = [1, 36 + 8 + 4 * len, 1, 36, u32::from_le_bytes(*b"SHEX"), 4 * len, 0x50, len];
        let mut code = b"DXBC".to_vec();
        code.extend([0; 16]);
        code.extend(head.iter().chain(&ops).flat_map(|d| d.to_le_bytes()));
        code
    }

    #[test]
    fn only_the_distance_and_the_checksum_change() {
        let code = container(0);
        let at = cut_at(&code).expect("the cut");
        assert_eq!(dword(&code, at), Some(1000f32.to_bits()));

        let out = without_cut(&code).expect("a new code");
        assert_eq!(dword(&out, at), Some(0));
        assert_eq!(out[4..20], checksum(&out[20..]));
        assert_eq!((&out[20..at], &out[at + 4..]), (&code[20..at], &code[at + 4..]));
    }

    #[test]
    fn another_discard_or_a_broken_file_is_left_alone() {
        assert_eq!(without_cut(&container(1)), None);
        let code = container(0);
        for n in 0..code.len() - 4 {
            without_cut(&code[..n]);
        }

        assert_eq!(without_cut(b"not a shader"), None);
    }

    /// Every shader below `$WCE_DXBC_DIR` (`.fxc`, the game's own): its checksum is the one worked out here.
    #[test]
    #[ignore = "needs the game's shaders"]
    fn checksums_of_the_games_shaders() {
        use rpfm_lib::files::{Decodeable, fxc::Fxc};
        let dir = std::env::var("WCE_DXBC_DIR").expect("WCE_DXBC_DIR");
        let (mut n, mut cuts) = (0, 0);
        for f in std::fs::read_dir(dir).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            let fxc = Fxc::decode(&mut std::io::Cursor::new(&bytes), &None).unwrap();
            let code = fxc.shader();
            assert_eq!(code[4..20], checksum(&code[20..]));
            n += 1;
            cuts += usize::from(without_cut(code).is_some());
        }

        println!("{n} shaders, {cuts} with a cut");
    }
}
