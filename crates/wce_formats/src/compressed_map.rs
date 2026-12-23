//! CA's `.compressed_map` (FASTBIN0, `TABLE_INDEXED`): a 16-bit raster cut into tiles, each tile compressed on its own. Three Kingdoms
//! has the heights and the water of its tiles in it (`hf_height_map.compressed_map`, `hf_height_map_mesh_delta`, `hf_water_map`) and
//! the rasters of its maps. docs/formats/compressed_map.md.
//!
//! ```text
//! "FASTBIN0", u16 version (2 or 3), u32 width, u32 height, u32 tile width, u32 tile height, f32 x 6 (version 2: x 2),
//! u16 length + "TABLE_INDEXED", u32 n + u32 offsets[n], u32 n + u16 sizes[n], u32 data length, the tiles
//! ```
//!
//! Tiles are row-major, row 0 first; edge tiles are full size, padded with the edge pixels. A tile is a block of a CHMF file
//! ([`crate::chmf`]); only the encoder's choice between the modes is another ([`encode_tile`]).

use crate::bytes::{ByteReader, Short};
use crate::chmf::{ChmfError, decode_block, pack};

const SIGNATURE: &[u8; 8] = b"FASTBIN0";
const TABLE: &str = "TABLE_INDEXED";

/// More pixels than any map has (Three Kingdoms' largest is 7,136 x 5,624): past this it is a broken file, not one to allocate for.
const MAX_PIXELS: u64 = 1 << 28;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct CompressedMapError(pub String);

impl From<Short> for CompressedMapError {
    fn from(s: Short) -> Self {
        Self(format!("truncated at {}", s.at))
    }
}

impl From<ChmfError> for CompressedMapError {
    fn from(e: ChmfError) -> Self {
        Self(e.0)
    }
}

type R<T> = Result<T, CompressedMapError>;

fn err<T>(s: impl Into<String>) -> R<T> {
    Err(CompressedMapError(s.into()))
}

/// A `.compressed_map` as stored: every tile kept as its bytes, so an unedited file writes back byte for byte.
#[derive(Clone, Debug, PartialEq)]
pub struct CompressedMap {
    pub version: u16,
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    /// Six floats, the second the lowest value and the fifth the highest: a pixel is `lowest + (highest - lowest) * pixel / 65535`.
    /// Version 2 has these two only.
    pub header: [f32; 6],
    pub tiles: Vec<Vec<u8>>,
}

impl CompressedMap {
    /// # Errors
    ///
    /// Not a version 2 or 3 `TABLE_INDEXED` file, or one whose tables do not fit.
    pub fn parse(bytes: &[u8]) -> R<Self> {
        let mut r = ByteReader::new(bytes);
        if r.take(8)? != SIGNATURE {
            return err("not FASTBIN0");
        }

        let version = r.u16()?;
        if !(2..=3).contains(&version) {
            return err(format!("version {version}"));
        }

        let (width, height, tile_width, tile_height) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        // A raw tile's bytes fit the u16 of its size.
        if tile_width == 0 || tile_height == 0 || u64::from(tile_width) * u64::from(tile_height) > u64::from(u16::MAX / 2) {
            return err(format!("tiles of {tile_width} x {tile_height}"));
        }

        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            return err(format!("{width} x {height} pixels"));
        }

        let header = if version == 2 {
            let [lowest, highest] = r.floats()?;
            [0.0, lowest, 0.0, 0.0, highest, 0.0]
        } else {
            r.floats()?
        };

        let n = r.u16()? as usize;
        if r.take(n)? != TABLE.as_bytes() {
            return err("not TABLE_INDEXED");
        }

        let count = r.count(4)?;
        if count as u64 != u64::from(width.div_ceil(tile_width)) * u64::from(height.div_ceil(tile_height)) {
            return err(format!("{count} tiles of {tile_width} x {tile_height} for {width} x {height} pixels"));
        }

        let offsets = (0..count).map(|_| r.u32()).collect::<Result<Vec<_>, _>>()?;
        if r.count(2)? != count {
            return err("offset and size tables differ in length");
        }

        let sizes = (0..count).map(|_| r.u16()).collect::<Result<Vec<_>, _>>()?;
        let length = r.count(1)?;
        let data = r.take(length)?;
        if r.left() != 0 {
            return err(format!("{} bytes left", r.left()));
        }

        let mut tiles = Vec::with_capacity(count);
        let mut next = 0usize;
        for (o, s) in offsets.iter().zip(&sizes) {
            // Each tile follows the previous one (writing them back in order reproduces the offsets).
            if *o as usize != next {
                return err(format!("tile at {o}, expected {next}"));
            }

            next += *s as usize;
            let Some(tile) = data.get(*o as usize..next) else { return err("tile out of the data") };
            tiles.push(tile.to_vec());
        }

        if next != length {
            return err("tiles do not fill the data");
        }

        Ok(Self { version, width, height, tile_width, tile_height, header, tiles })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.tiles.iter().map(Vec::len).sum::<usize>() + 64);
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(&self.version.to_le_bytes());
        for v in [self.width, self.height, self.tile_width, self.tile_height] {
            out.extend_from_slice(&v.to_le_bytes());
        }

        let range = [self.header[1], self.header[4]];
        for h in if self.version == 2 { &range[..] } else { &self.header[..] } {
            out.extend_from_slice(&h.to_le_bytes());
        }

        out.extend_from_slice(&(TABLE.len() as u16).to_le_bytes());
        out.extend_from_slice(TABLE.as_bytes());
        out.extend_from_slice(&(self.tiles.len() as u32).to_le_bytes());
        let mut offset = 0u32;
        for t in &self.tiles {
            out.extend_from_slice(&offset.to_le_bytes());
            offset += t.len() as u32;
        }

        out.extend_from_slice(&(self.tiles.len() as u32).to_le_bytes());
        for t in &self.tiles {
            out.extend_from_slice(&(t.len() as u16).to_le_bytes());
        }

        out.extend_from_slice(&offset.to_le_bytes());
        for t in &self.tiles {
            out.extend_from_slice(t);
        }

        out
    }

    /// The pixels, row by row (`width * height`).
    ///
    /// # Errors
    ///
    /// A tile of an unknown mode or too short.
    pub fn pixels(&self) -> R<Vec<u16>> {
        let (tw, th) = (self.tile_width as usize, self.tile_height as usize);
        let (w, h) = (self.width as usize, self.height as usize);
        let across = w.div_ceil(tw);
        let mut out = vec![0u16; w * h];
        let mut values = Vec::with_capacity(tw * th);
        for (i, t) in self.tiles.iter().enumerate() {
            values.clear();
            decode_block(t, tw * th, &mut values)?;
            let (tx, ty) = (i % across, i / across);
            for y in 0..th {
                for x in 0..tw {
                    let (px, py) = (tx * tw + x, ty * th + y);
                    if px < w && py < h {
                        out[py * w + px] = values[y * tw + x];
                    }
                }
            }
        }

        Ok(out)
    }

    /// The version 3 map of these pixels (`width * height`, row by row), its tiles compressed as BOB compresses them.
    pub fn from_pixels(width: u32, height: u32, tile: (u32, u32), header: [f32; 6], pixels: &[u16]) -> Self {
        let (tw, th) = (tile.0 as usize, tile.1 as usize);
        let (w, h) = (width as usize, height as usize);
        let (across, down) = (w.div_ceil(tw), h.div_ceil(th));
        let mut tiles = Vec::with_capacity(across * down);
        for ty in 0..down {
            for tx in 0..across {
                // edge tiles are padded with the edge pixels
                let values: Vec<u16> = (0..th)
                    .flat_map(|y| (0..tw).map(move |x| (x, y)))
                    .map(|(x, y)| pixels[(ty * th + y).min(h - 1) * w + (tx * tw + x).min(w - 1)])
                    .collect();
                tiles.push(encode_tile(&values));
            }
        }

        Self { version: 3, width, height, tile_width: tile.0, tile_height: tile.1, header, tiles }
    }
}

/// A tile as BOB compresses it: one value a one-value palette; else a palette (its values in the order they first appear, at most 127) or
/// the minimum and deltas (at most 13 bits), whichever has fewer bits a pixel, the deltas on a tie; else raw. (CHMF's encoder sorts the
/// palette, lets it have 128 values and compares the bytes: [`crate::chmf::encode_block`].)
fn encode_tile(values: &[u16]) -> Vec<u8> {
    let mut palette: Vec<u16> = vec![];
    for &v in values {
        if !palette.contains(&v) {
            palette.push(v);
        }
    }

    if palette.len() == 1 {
        let mut out = vec![0u8];
        out.extend_from_slice(&palette[0].to_le_bytes());
        return out;
    }

    let (min, max) = (values.iter().copied().min().unwrap_or(0), values.iter().copied().max().unwrap_or(0));
    let delta_bits = u16::BITS - (max - min).leading_zeros();
    let palette_bits = (palette.len() <= 127).then(|| usize::BITS - (palette.len() - 1).leading_zeros());
    if delta_bits <= 13 && palette_bits.is_none_or(|p| delta_bits <= p) {
        let mut out = vec![127 + delta_bits as u8];
        out.extend_from_slice(&min.to_le_bytes());
        pack(values.iter().map(|v| u32::from(v - min)), delta_bits, &mut out);
        return out;
    }

    if let Some(bits) = palette_bits {
        let mut out = vec![(palette.len() - 1) as u8];
        for p in &palette {
            out.extend_from_slice(&p.to_le_bytes());
        }

        pack(values.iter().map(|v| palette.iter().position(|p| p == v).unwrap_or(0) as u32), bits, &mut out);
        return out;
    }

    let mut out = vec![143];
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_gets_the_mode_bob_picks_and_comes_back() {
        let tile = |f: fn(u16) -> u16| (0..256).map(f).collect::<Vec<u16>>();
        for (values, mode) in [
            (tile(|_| 7), 0),
            // One bit a pixel either way: the deltas; far apart: the palette.
            (tile(|i| 5 + i % 2), 128),
            (tile(|i| if i % 3 == 0 { 100 } else { 4000 }), 1),
            // The largest palette, and one value more.
            (tile(|i| i % 127 * 500), 126),
            (tile(|i| i % 128 * 500), 143),
            // 256 values: deltas of up to 13 bits, then raw.
            (tile(|i| 1000 + i), 135),
            (tile(|i| i * 32), 140),
            (tile(|i| i * 33), 143),
            (tile(|i| i * 257), 143),
        ] {
            let t = encode_tile(&values);
            assert_eq!(t[0], mode);
            let mut again = vec![];
            decode_block(&t, 256, &mut again).unwrap();
            assert_eq!(again, values, "mode {mode}");
        }

        // A palette keeps the order its values first appear in.
        assert_eq!(encode_tile(&[9000, 10, 9000, 9000]), [1, 0x28, 0x23, 10, 0, 0b0010]);
    }

    #[test]
    fn maps_round_trip_in_both_versions() {
        let pixels: Vec<u16> = (0..20 * 20).map(|i| (i * 37 % 500) as u16).collect();
        let mut m = CompressedMap::from_pixels(20, 20, (16, 16), [0.0, -2.0, 0.0, 0.0, 0.5, 0.0], &pixels);
        assert_eq!(m.tiles.len(), 4);
        let three = m.write();
        assert_eq!(CompressedMap::parse(&three).unwrap(), m);
        assert_eq!(CompressedMap::parse(&three).unwrap().pixels().unwrap(), pixels);

        m.version = 2;
        let two = m.write();
        assert_eq!(two.len(), three.len() - 16, "two floats instead of six");
        assert_eq!(CompressedMap::parse(&two).unwrap(), m);
    }
}
