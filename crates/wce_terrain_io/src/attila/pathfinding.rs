//! A campaign map's `pathfinding.ppd` (`campaign_maps/<map>/pathfinding.ppd`, read by `CAMPAIGN_PATHFINDER_DATA_SOURCE` and
//! `CAMPAIGN_PATHFINDER::CAMPAIGN_PATHFINDER`; docs/re/terry.md, "Roads"). Its roads are read; every other section is walked over so that
//! the reader knows where the roads are, and kept as bytes, so a file writes back as it was read.
//!
//! The layout, little-endian (Attila's Linux build):
//!
//! - header: 8 bytes `\x89PPD\r\n\x1a\n`, u32 version (1 or 2), u32 region count, the regions' keys (u32 length + bytes each; a road's
//!   region index is 1-based into this list), u16 width, u16 height (the hex map's);
//! - the hexes: width x height x 8 bytes (`HEX`: six edge costs ...);
//! - the movement costs: u32 count, a u16 each;
//! - the tile groups: u16 count, each u16 high-level connectivity index and u16 region;
//! - per region of the header's list, its state: u16 count of hex edges, each 5 bytes (u16 column, u16 row, u8 edge mask);
//! - the beaches: u16 count, each u16 land and u16 sea connectivity index, then two edge lists (u16 count, 5 bytes an edge);
//! - the beaches' connectivity pairs: u16 count, 4 bytes each;
//! - linked edges: u16 count, each two position lists (u16 count, 4 bytes a position);
//! - the heuristic cache (`HEURISTIC_CACHE::load`): tile groups squared u32s, then a u32 count n and (n + tile groups) u32s;
//! - the roads: u16 count; a road (`ROAD::construct`) a u32 count of region pairs, the pairs (two u16 region indices, 1-based, 0
//!   none), a u16 count of hex edges, each u16 column, u16 row, u8 edge mask (`LOGICAL_POSITION`: the hex map's column and row, row 0
//!   the south edge);
//! - version 2: the restrictions: u8 count, each a u32 count of edges, 5 bytes an edge;
//! - 4 bytes no loader reads (a checksum?).
//!
//! `main_attila_map` reads to its last byte this way.

use wce_formats::bytes::{ByteReader, Short};

/// The file's magic.
const MAGIC: &[u8; 8] = b"\x89PPD\r\n\x1a\n";

/// The bytes after the last section (`main_attila_map`: 4, no loader reads them).
const TRAILER: usize = 4;

/// A road: the region pairs whose road bonus sets its level and the hex edges it runs on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Road {
    /// Region indices into [`Pathfinding::regions`], 1-based (0: none).
    pub pairs: Vec<(u16, u16)>,

    /// The hex edges, in the file's order: column, row (row 0 the south edge), the edges' mask.
    pub edges: Vec<(u16, u16, u8)>,
}

/// A `pathfinding.ppd`: its header, its roads and where they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pathfinding {
    pub version: u32,
    pub regions: Vec<String>,
    pub width: u16,
    pub height: u16,
    pub roads: Vec<Road>,

    /// The version-2 restriction states after the roads.
    pub restrictions: usize,

    /// The bytes before the road count and after the roads, kept as they are.
    head: Vec<u8>,
    tail: Vec<u8>,
}

/// A u16 count of `size`-byte items, skipped.
fn skip_list16(r: &mut ByteReader, size: usize) -> Result<(), Short> {
    let n = usize::from(r.u16()?);
    r.take(n * size).map(|_| ())
}

impl Pathfinding {
    /// Reads a `pathfinding.ppd` to its end.
    ///
    /// # Errors
    ///
    /// Not a ppd, a version other than 1 or 2, a section running past the end, or bytes left after the last section.
    pub fn read(b: &[u8]) -> Result<Self, String> {
        Self::parse(b).map_err(|e| format!("pathfinding.ppd: {e}"))
    }

    fn parse(b: &[u8]) -> Result<Self, String> {
        let mut r = ByteReader::new(b);
        if r.take(8)? != MAGIC {
            return Err("not a PPD file".to_owned());
        }

        let version = r.u32()?;
        if !(1..=2).contains(&version) {
            return Err(format!("version {version}"));
        }

        let regions = (0..r.u32()?).map(|_| r.text32()).collect::<Result<Vec<_>, _>>()?;
        let (width, height) = (r.u16()?, r.u16()?);
        r.take(usize::from(width) * usize::from(height) * 8)?;
        let costs = r.u32()? as usize;
        r.take(costs * 2)?;
        let tile_groups = usize::from(r.u16()?);
        r.take(tile_groups * 4)?;
        for _ in &regions {
            skip_list16(&mut r, 5)?;
        }

        for _ in 0..r.u16()? {
            r.take(4)?;
            skip_list16(&mut r, 5)?;
            skip_list16(&mut r, 5)?;
        }

        skip_list16(&mut r, 4)?;
        for _ in 0..r.u16()? {
            skip_list16(&mut r, 4)?;
            skip_list16(&mut r, 4)?;
        }

        r.take(tile_groups * tile_groups * 4)?;
        let n = r.u32()? as usize;
        r.take((n + tile_groups) * 4)?;
        let head = b[..r.p].to_vec();
        let mut roads = vec![];
        for _ in 0..r.u16()? {
            let pairs = (0..r.u32()?).map(|_| Ok((r.u16()?, r.u16()?))).collect::<Result<Vec<_>, Short>>()?;
            let edges = (0..r.u16()?).map(|_| Ok((r.u16()?, r.u16()?, r.u8()?))).collect::<Result<Vec<_>, Short>>()?;
            roads.push(Road { pairs, edges });
        }

        let tail_at = r.p;
        let mut restrictions = 0;
        if version > 1 {
            for _ in 0..r.u8()? {
                let n = r.u32()? as usize;
                r.take(n * 5)?;
                restrictions += 1;
            }
        }

        // The last 4 bytes: read by none of the pathfinder's loaders (a checksum?), kept.
        if b.len() - r.p != TRAILER {
            return Err(format!("{} bytes after the last section, not {TRAILER}", b.len() - r.p));
        }

        Ok(Self { version, regions, width, height, roads, restrictions, head, tail: b[tail_at..].to_vec() })
    }

    /// The file's bytes (as read, with the roads written from [`Self::roads`]).
    ///
    /// # Panics
    ///
    /// More than 65 535 roads or edges in a road.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        out.extend(u16::try_from(self.roads.len()).expect("at most 65 535 roads").to_le_bytes());
        for road in &self.roads {
            out.extend(u32::try_from(road.pairs.len()).unwrap_or(u32::MAX).to_le_bytes());
            for (a, b) in &road.pairs {
                out.extend(a.to_le_bytes());
                out.extend(b.to_le_bytes());
            }

            out.extend(u16::try_from(road.edges.len()).expect("at most 65 535 edges a road").to_le_bytes());
            for (c, r, m) in &road.edges {
                out.extend(c.to_le_bytes());
                out.extend(r.to_le_bytes());
                out.push(*m);
            }
        }

        out.extend(&self.tail);
        out
    }

    /// Where the road count is in the file.
    #[must_use]
    pub fn roads_offset(&self) -> usize {
        self.head.len()
    }

    /// A pair's region key (1-based index; none for 0 or past the list).
    #[must_use]
    pub fn region(&self, index: u16) -> Option<&str> {
        self.regions.get(usize::from(index).checked_sub(1)?).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version-2 ppd of one region, a 1 x 1 map, no beaches, one tile group, one road and one restriction.
    fn sample() -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        b.extend(b"r_a");
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend([0u8; 8]);
        b.extend(1u32.to_le_bytes());
        b.extend(7u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend([0u8; 4]);
        b.extend(1u16.to_le_bytes());
        b.extend([0, 0, 0, 0, 9]);
        b.extend(0u16.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend([0u8; 4]);
        b.extend(0u32.to_le_bytes());
        b.extend([0u8; 4]);
        b.extend(1u16.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend([5, 0, 6, 0, 18, 5, 0, 7, 0, 36]);
        b.push(1);
        b.extend(1u32.to_le_bytes());
        b.extend([1, 0, 2, 0, 3]);
        b.extend([0xaa, 0xbb, 0xcc, 0xdd]);
        b
    }

    #[test]
    fn reads_roads_and_round_trips() {
        let b = sample();
        let p = Pathfinding::read(&b).expect("ppd");
        assert_eq!(p.regions, ["r_a"]);
        assert_eq!(p.roads, [Road { pairs: vec![(1, 1)], edges: vec![(5, 6, 18), (5, 7, 36)] }]);
        assert_eq!(p.region(1), Some("r_a"));
        assert_eq!(p.region(0), None);
        assert_eq!(p.restrictions, 1);
        assert_eq!(p.to_bytes(), b);
        assert!(Pathfinding::read(&b[..b.len() - 1]).is_err());
    }
}
