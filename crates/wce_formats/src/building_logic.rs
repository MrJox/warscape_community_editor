//! A building's logic file (`<key>_tech.cs2.parsed`), version 13, Attila's: what the game has of each piece at each damage level but the
//! drawn model. rpfm_lib reads the file too, but refuses pipe types it has no name for (BOB writes 18), so files written or compared
//! here go through this. Fields are named as in the game's Linux build (docs/re/buildings.md, docs/re/platforms_and_bridges.md).
//!
//! Little endian; strings are a u16 count of UTF-16 units, lists a u32 count. [`Logic::parse`] and [`Logic::bytes`] give a file back byte
//! for byte.

use crate::bytes::{ByteReader, Short};

pub const VERSION: u32 = 13;

/// Something of the file: its fields in the file's order.
trait Field: Sized {
    /// The least bytes it takes: a count no file could hold is an error, not an allocation.
    const LEAST: usize;
    fn read(r: &mut ByteReader<'_>) -> Result<Self, Short>;
    fn write(&self, out: &mut Vec<u8>);
}

macro_rules! numbers {
    ($($t:ty: $read:ident),*) => {$(
        impl Field for $t {
            const LEAST: usize = size_of::<$t>();

            fn read(r: &mut ByteReader<'_>) -> Result<Self, Short> {
                r.$read()
            }

            fn write(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
        }
    )*};
}

numbers!(u8: u8, i16: i16, u32: u32, i32: i32, f32: f32);

impl<const N: usize> Field for [f32; N] {
    const LEAST: usize = 4 * N;

    fn read(r: &mut ByteReader<'_>) -> Result<Self, Short> {
        r.floats()
    }

    fn write(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|v| v.write(out));
    }
}

impl Field for String {
    const LEAST: usize = 2;

    fn read(r: &mut ByteReader<'_>) -> Result<Self, Short> {
        let n = usize::from(r.u16()?);
        Ok(Self::from_utf16_lossy(&r.utf16(n)?))
    }

    fn write(&self, out: &mut Vec<u8>) {
        let units: Vec<u16> = self.encode_utf16().collect();
        out.extend((units.len() as u16).to_le_bytes());
        units.iter().for_each(|u| out.extend(u.to_le_bytes()));
    }
}

impl<T: Field> Field for Vec<T> {
    const LEAST: usize = 4;

    fn read(r: &mut ByteReader<'_>) -> Result<Self, Short> {
        let n = r.count(T::LEAST)?;
        (0..n).map(|_| T::read(r)).collect()
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend((self.len() as u32).to_le_bytes());
        self.iter().for_each(|v| v.write(out));
    }
}

macro_rules! records {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $t:ty,)* })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name {
            $($(#[$field_doc])* pub $field: $t,)*
        }

        impl Field for $name {
            const LEAST: usize = 0 $(+ <$t as Field>::LEAST)*;

            fn read(r: &mut ByteReader<'_>) -> Result<Self, Short> {
                Ok(Self { $($field: Field::read(r)?,)* })
            }

            fn write(&self, out: &mut Vec<u8>) {
                $(self.$field.write(out);)*
            }
        }
    )*};
}

/// A box: the least x, y, z, then the greatest.
pub type Extents = [f32; 6];

/// For a row vector: the translation is the last row.
pub type Matrix = [f32; 16];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

records! {
    Logic {
        extents: Extents,

        /// The place of the capture flag; no name without one.
        flag: Placed,
        unknown: i32,
        pieces: Vec<Piece>,
    }

    /// A name and a transform: a flag, an arrow emitter, a point that can burn.
    Placed {
        name: String,
        matrix: Matrix,
    }

    Piece {
        name: String,
        node_name: String,
        matrix: Matrix,

        /// The piece that takes this one down with it; -1: none.
        parent: i32,
        levels: Vec<Level>,
        unknown: f32,
    }

    /// A piece at a damage level (`piece01_destruct01`).
    Level {
        name: String,
        index: u32,
        collision: Collision,

        /// Counts of lists no file read has.
        windows: i32,
        doors: i32,
        gates: Vec<Gate>,
        outlines: Vec<Outline>,
        pipes: Vec<Pipe>,
        footprints: Vec<Vec<Corner>>,
        platforms: Vec<Platform>,
        hit_points_threshold: i32,
        extents: Extents,
        cannon_emitters: i32,
        arrow_emitters: Vec<Placed>,
        docking_points: i32,
        soft_collisions: Vec<SoftCollision>,
        vfx_emitters: Vec<Placed>,
        files: Vec<FileRef>,
        ef_lines: Vec<FiringLine>,
        docking_lines: Vec<Docking>,

        /// Where the collision can burn, and the closed gate's; `gate_ajar_*` the open one's.
        incendiary_points: Vec<Placed>,
        gate_ajar_incendiary_points: Vec<Placed>,

        /// For each of those points, the triangles nearest to it.
        influence: Vec<Vec<i16>>,
        gate_ajar_influence: Vec<Vec<i16>>,
    }

    Collision {
        name: String,
        matrix_index: i32,
        parent_index: i32,
        vertices: Vec<[f32; 3]>,
        faces: Vec<Face>,
    }

    Face {
        index: i32,
        used: u8,
        vertices: Three,
        edges: Edges,
        kind: i32,
    }

    Three {
        a: i32,
        b: i32,
        c: i32,
    }

    Edges {
        ab: Edge,
        bc: Edge,
        ca: Edge,
    }

    Edge {
        from: i32,
        to: i32,
        face: i32,

        /// 0 to 2 in its face.
        number: i32,

        /// The face on its other side; -1: none.
        across: i32,
    }

    Gate {
        closed: Collision,
        ajar: Collision,
        unknown: [f32; 2],
    }

    Outline {
        name: String,
        points: Vec<[f32; 3]>,
        kind: u32,
    }

    Pipe {
        name: String,
        points: Vec<[f32; 3]>,
        kind: i32,
    }

    Corner {
        point: [f32; 2],
        kind: u32,
    }

    Platform {
        normal: [f32; 3],
        points: Vec<[f32; 3]>,
        no_teleport: u8,
        is_ground: u8,
        disabled: u8,
    }

    SoftCollision {
        name: String,
        matrix: Matrix,
        node: i16,
        radius: f32,
        height: f32,
    }

    /// Another building placed with this one.
    FileRef {
        name: String,
        key: String,
        matrix: Matrix,
        node: i16,
    }

    FiringLine {
        name: String,
        action: i32,
        start: [f32; 3],
        end: [f32; 3],
        direction: [f32; 3],

        /// The platform it is on; -1: none.
        platform: i32,
    }

    Docking {
        name: String,
        start: [f32; 2],
        end: [f32; 2],
        direction: [f32; 2],
    }
}

impl Edges {
    pub fn all(&self) -> [&Edge; 3] {
        [&self.ab, &self.bc, &self.ca]
    }
}

impl Three {
    pub fn all(&self) -> [i32; 3] {
        [self.a, self.b, self.c]
    }
}

impl Logic {
    /// # Errors
    ///
    /// The file is another version, ends early, or has more after its end.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let mut r = ByteReader::new(bytes);
        let short = |s: Short| format!("the logic file ends early, at byte {}", s.at);
        let version = r.u32().map_err(short)?;
        if version != VERSION {
            return Err(format!("logic file version {version}, not {VERSION}"));
        }

        let out = Self::read(&mut r).map_err(short)?;
        if r.left() > 0 { Err(format!("{} bytes after the logic file's end", r.left())) } else { Ok(out) }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut out = VERSION.to_le_bytes().to_vec();
        self.write(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_reads_back_and_short_files_are_errors() {
        let level = Level {
            name: "piece01_destruct01".into(),
            collision: Collision {
                vertices: vec![[1.0, 2.0, 3.0]],
                faces: vec![Face { index: 4, ..Face::default() }],
                ..Collision::default()
            },
            pipes: vec![Pipe { name: "p".into(), points: vec![[0.5; 3]], kind: 28 }],
            influence: vec![vec![1, 2], vec![]],
            ..Level::default()
        };
        let logic = Logic { pieces: vec![Piece { name: "piece01".into(), levels: vec![level], ..Piece::default() }], ..Logic::default() };
        let bytes = logic.bytes();
        assert_eq!(Logic::parse(&bytes), Ok(logic));
        assert_eq!(Face::LEAST, 81);
        assert!((0..bytes.len()).all(|n| Logic::parse(&bytes[..n]).is_err()));
        assert!(Logic::parse(&[bytes, vec![0]].concat()).is_err());
    }
}
