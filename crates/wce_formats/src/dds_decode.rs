//! CPU decoding of the DDS files the terrain bake reads (DXT1 / DXT3 / DXT5 and uncompressed 32-bit BGRA / RGBA): one mip level to RGBA8. The
//! renderer uploads DDS files as they are; this is for code that has to read the pixels (the terrain colour bake).

/// An RGBA8 image, rows top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rgba8Image {
    pub w: u32,
    pub h: u32,

    /// w * h * 4 bytes: r, g, b, a.
    pub px: Vec<u8>,
}

impl Rgba8Image {
    pub fn at(&self, x: u32, y: u32) -> &[u8] {
        let i = (y as usize * self.w as usize + x as usize) * 4;
        &self.px[i..i + 4]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DdsInfo {
    pub width: u32,
    pub height: u32,
    pub mips: u32,

    /// "DXT1", "DXT3", "DXT5", "BGRA8", "RGBA8" or "" when not supported.
    pub format: &'static str,

    /// Where the pixels start: 128, or 148 after a DX10 header (Three Kingdoms' BC1 / BC2 / BC3 as DXGI formats 70 to 78).
    pub data_offset: usize,
}

impl Default for DdsInfo {
    fn default() -> Self {
        Self { width: 0, height: 0, mips: 1, format: "", data_offset: 128 }
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn rgb565(c: u16) -> [u8; 3] {
    let (r, g, b) = ((c >> 11) & 31, (c >> 5) & 63, c & 31);
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

/// A BC1 block (8 bytes) to 16 RGBA pixels. Without `allow_alpha` (the colour half of DXT3 / DXT5) the four-colour palette is always used.
pub fn decode_bc1_block(blk: &[u8], allow_alpha: bool) -> [[u8; 4]; 16] {
    let (c0, c1) = (u16::from_le_bytes([blk[0], blk[1]]), u16::from_le_bytes([blk[2], blk[3]]));
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let mut pal = [[0u8, 0, 0, 255]; 4];
    pal[0][..3].copy_from_slice(&p0);
    pal[1][..3].copy_from_slice(&p1);
    if c0 > c1 || !allow_alpha {
        for k in 0..3 {
            pal[2][k] = ((2 * u32::from(p0[k]) + u32::from(p1[k])) / 3) as u8;
            pal[3][k] = ((u32::from(p0[k]) + 2 * u32::from(p1[k])) / 3) as u8;
        }
    } else {
        for k in 0..3 {
            pal[2][k] = ((u32::from(p0[k]) + u32::from(p1[k])) / 2) as u8;
            pal[3][k] = 0;
        }

        pal[3][3] = 0;
    }

    let bits = u32_at(blk, 4);
    std::array::from_fn(|i| pal[((bits >> (2 * i)) & 3) as usize])
}

/// A BC3 alpha block (8 bytes) to 16 alpha values.
pub fn decode_bc3_alpha_block(blk: &[u8]) -> [u8; 16] {
    let mut a = [0u32; 8];
    a[0] = u32::from(blk[0]);
    a[1] = u32::from(blk[1]);
    if a[0] > a[1] {
        for k in 1..7 {
            a[k + 1] = ((7 - k as u32) * a[0] + k as u32 * a[1]) / 7;
        }
    } else {
        for k in 1..5 {
            a[k + 1] = ((5 - k as u32) * a[0] + k as u32 * a[1]) / 5;
        }

        a[6] = 0;
        a[7] = 255;
    }

    let bits = (0..6).fold(0u64, |bits, i| bits | (u64::from(blk[2 + i]) << (8 * i)));
    std::array::from_fn(|i| a[((bits >> (3 * i)) & 7) as usize] as u8)
}

/// Reads the header only (needs the first 128 bytes). `format` is empty for anything the decoder does not handle.
pub fn dds_info(f: &[u8]) -> DdsInfo {
    let mut i = DdsInfo::default();
    if f.len() < 128 || &f[..4] != b"DDS " {
        return i;
    }

    i.height = u32_at(f, 12);
    i.width = u32_at(f, 16);
    i.mips = u32_at(f, 28).max(1);
    i.data_offset = 128;
    let pf_flags = u32_at(f, 80);
    if pf_flags & 4 != 0 {
        // DDPF_FOURCC.
        i.format = match &f[84..88] {
            b"DXT1" => "DXT1",
            b"DXT3" => "DXT3",
            b"DXT5" => "DXT5",
            b"DX10" if f.len() >= 148 => {
                i.data_offset = 148;
                match u32_at(f, 128) {
                    70..=72 => "DXT1",
                    73..=75 => "DXT3",
                    76..=78 => "DXT5",
                    _ => "",
                }
            }
            _ => "",
        };
    } else if pf_flags & 0x40 != 0 && u32_at(f, 88) == 32 {
        // DDPF_RGB, 32 bits.
        let (rm, bm) = (u32_at(f, 92), u32_at(f, 100));
        if rm == 0x00ff_0000 && bm == 0x0000_00ff {
            i.format = "BGRA8";
        } else if rm == 0x0000_00ff && bm == 0x00ff_0000 {
            i.format = "RGBA8";
        }
    }

    i
}

/// The top level's rows of a DDS of `bits` a pixel, uncompressed, with the plain 128-byte header the campaign and battle maps' files
/// have: its width, height and bytes.
fn plain_rows(f: &[u8], bits: usize) -> Option<(u32, u32, &[u8])> {
    let u = |at: usize| f.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    if f.get(..4)? != b"DDS " {
        return None;
    }

    let (h, w) = (u(12)?, u(16)?);
    let size = (w as usize).checked_mul(h as usize)?.checked_mul(bits / 8)?;
    Some((w, h, f.get(128..)?.get(..size)?))
}

/// A 16-bit single-channel DDS's samples as they are in the file (little-endian, row by row): its width, height and rows.
#[must_use]
pub fn l16_rows(f: &[u8]) -> Option<(u32, u32, &[u8])> {
    plain_rows(f, 16)
}

/// An uncompressed 32-bit DDS's pixels (B, G, R, A bytes) as RGBA: its width, height and pixels.
#[must_use]
pub fn rgba32(f: &[u8]) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if f.get(88..92)? != 32u32.to_le_bytes() {
        return None;
    }

    let (w, h, px) = plain_rows(f, 32)?;
    Some((w, h, px.as_chunks::<4>().0.iter().map(|c| [c[2], c[1], c[0], c[3]]).collect()))
}

/// Decodes mip level `mip` (0 = the largest; clamped to the last one).
///
/// # Errors
///
/// The file is not a supported DDS, or shorter than its header says.
pub fn dds_decode_mip(f: &[u8], mip: u32) -> Result<Rgba8Image, &'static str> {
    let info = dds_info(f);
    if info.format.is_empty() {
        return Err("not a DDS file, or a format the decoder does not read (DXT1/3/5, 32-bit RGB)");
    }

    let mip = mip.min(info.mips - 1);
    let block = info.format.starts_with('D');
    let blk_bytes = if info.format == "DXT1" { 8 } else { 16 };
    // The sizes are checked: a header's width and height can be anything, and a wrapped size would pass the length check below.
    let size = |w: u32, h: u32| {
        if block {
            (w.div_ceil(4).max(1) as usize).checked_mul(h.div_ceil(4).max(1) as usize)?.checked_mul(blk_bytes)
        } else {
            (w as usize).checked_mul(h as usize)?.checked_mul(4)
        }
    };
    const SHORT: &str = "the file is shorter than its header says";
    let mut off = info.data_offset;
    let (mut w, mut h) = (info.width, info.height);
    for _ in 0..mip {
        // Past the file's end no later mip can be in it: stop there (a header can say four billion mips).
        off = size(w, h).and_then(|s| off.checked_add(s)).filter(|&o| o <= f.len()).ok_or(SHORT)?;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }

    if size(w, h).and_then(|s| off.checked_add(s)).is_none_or(|end| end > f.len()) {
        return Err(SHORT);
    }

    let mut out = Rgba8Image { w, h, px: vec![255; w as usize * h as usize * 4] };
    if !block {
        for (d, s) in out.px.as_chunks_mut::<4>().0.iter_mut().zip(f[off..].as_chunks::<4>().0) {
            *d = if info.format == "BGRA8" { [s[2], s[1], s[0], s[3]] } else { *s };
        }

        return Ok(out);
    }

    let (bw, bh) = (w.div_ceil(4).max(1), h.div_ceil(4).max(1));
    for by in 0..bh {
        for bx in 0..bw {
            let at = off + (by as usize * bw as usize + bx as usize) * blk_bytes;
            let blk = &f[at..at + blk_bytes];
            let mut px = if info.format == "DXT1" { decode_bc1_block(blk, true) } else { decode_bc1_block(&blk[8..], false) };
            if info.format == "DXT5" {
                for (p, a) in px.iter_mut().zip(decode_bc3_alpha_block(blk)) {
                    p[3] = a;
                }
            } else if info.format == "DXT3" {
                // 4-bit alpha.
                for (i, p) in px.iter_mut().enumerate() {
                    p[3] = ((blk[i / 2] >> (4 * (i & 1))) & 15) * 17;
                }
            }

            for (i, p) in px.iter().enumerate() {
                let (x, y) = (bx * 4 + (i & 3) as u32, by * 4 + (i >> 2) as u32);
                if x < w && y < h {
                    let o = (y as usize * w as usize + x as usize) * 4;
                    out.px[o..o + 4].copy_from_slice(p);
                }
            }
        }
    }

    Ok(out)
}
