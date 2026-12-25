//! `CS2`: the raw scenes the Cas2 exporters of 3ds Max, MotionBuilder and Blender write (`raw_data/...`), which BOB turns into models,
//! buildings, skeletons and clips. Little endian: the magic `01 32 53 43`, then chunks of u32 size (the 8-byte head included), u32 type,
//! the payload. Strings are a u16 count of UTF-16 units, lists a u32 count. Fields come and go with the version (an f32, compared as such).
//! What the versions before 1.15 have comes from ToolDataBuilderDll's loader (`FUN_10274120`); the kits' files are 1.15 and 1.16.
//!
//! | Type | Chunk | Here |
//! |---|---|---|
//! | 0 | header: version, exporter, source | `version`, `exporter`, `source` |
//! | 1 | 24 u32, among them how many chunks of each type follow | checked, then dropped |
//! | 2 | f32 start and end in seconds, then an ambient colour track and zeros | [`Cas2Timeline`] |
//! | 22 | an integer track, absent but in MotionBuilder's files | `frame_track` |
//! | 6 | camera | [`Cas2Camera`] |
//! | 7 | rigid mesh | [`Cas2Mesh`] |
//! | 10 | skinned mesh | [`Cas2Skinned`] |
//! | 11 | lines | [`Cas2Lines`] |
//! | 12 | the scene's nodes, the root first | [`Cas2Node`] |
//! | 13 | material | [`Cas2Material`] |
//!
//! Every other type (5 a light, 16 and 18 instances of a mesh, 17 a helper, by the exporter's class names) is in none of the 701 kit files,
//! so its layout is unproven: it is kept whole in `other`, for the caller to report.
//!
//! - An **object** (6, 7, 10, 11) starts with its name, two strings, a u32 id, from 1.04 attributes, and from 1.13 its bounds (a track of
//!   boxes; a camera has none).
//! - **Attributes**: string ones (a key, a list of strings), then integer, float, vec3 and vec4 ones (a key and a track).
//! - A **track**: u32 present; then u32 type, u32 and f32 (0 in every file read), a list of f32 keys (seconds), a list of as many values.
//!   Types: 0 float, 1 two floats (a range), 2 colour, 3 vec3, 4 vec2, 5 and 6 quaternion, 7 rectangle, 8 integer, 9 vec4, 11 box.

use crate::bytes::{ByteReader, Short, format_reader};
use std::fmt;

#[derive(Debug)]
pub struct Cas2Error(pub String);

impl fmt::Display for Cas2Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Cas2Error {}

type Result<T> = std::result::Result<T, Cas2Error>;

/// An animated value: `values[i]` at `keys[i]` seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track<T> {
    pub kind: u32,
    /// Between the type and the keys; zeros in every file read.
    pub unknown: (u32, f32),
    pub keys: Vec<f32>,
    pub values: Vec<T>,
}

/// An attribute's name and its track (none: written as absent).
pub type Named<T> = (String, Option<Track<T>>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attributes {
    pub strings: Vec<(String, Vec<String>)>,
    pub ints: Vec<Named<i32>>,
    pub floats: Vec<Named<f32>>,
    pub vec3s: Vec<Named<[f32; 3]>>,
    pub vec4s: Vec<Named<[f32; 4]>>,
}

/// What every object starts with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Object {
    pub name: String,
    /// The second string.
    pub note: String,
    /// 3ds Max's user-defined properties, a text of `key = value` lines.
    pub properties: String,
    pub id: u32,
    pub attributes: Attributes,
    /// Boxes, the minimum first.
    pub bounds: Option<Track<[f32; 6]>>,
}

/// A rigid mesh: its vertices (position, normal, colour, one texture coordinate per channel) and triangles (the face groups' in order).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Mesh {
    pub object: Cas2Object,
    /// A list before the channels, empty in every file read.
    pub unknown: Vec<u32>,
    /// 3ds Max's numbers of the texture coordinate channels, in the order of a vertex's `uvs`.
    pub uv_channels: Vec<u32>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colours: Vec<[f32; 4]>,
    pub uvs: Vec<Vec<[f32; 3]>>,
    pub faces: Vec<[u32; 3]>,
    /// Each face group's triangle count and its material, an index into the file's materials (-1: none).
    pub groups: Vec<(usize, i32)>,
    /// The last u32: 0, 3 or 8 in the files read.
    pub flags: u32,
}

/// A vertex's bones (scene node index, weight) and its position and normal before skinning.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Skin {
    pub bones: Vec<(u32, f32)>,
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// A skinned mesh: `skin` has an entry a vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Skinned {
    pub mesh: Cas2Mesh,
    pub skin: Vec<Cas2Skin>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Line {
    pub points: Vec<[f32; 3]>,
    /// Pairs of points.
    pub segments: Vec<[u32; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Lines {
    pub object: Cas2Object,
    pub lines: Vec<Cas2Line>,
    pub flags: u32,
}

/// A camera. The six files read are copies of one with two cameras: the fields' names are read off their values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Camera {
    pub object: Cas2Object,
    /// Height by width.
    pub aspect: f32,
    pub distance: Option<Track<f32>>,
    /// Radians.
    pub field_of_view: Option<Track<f32>>,
    pub unknown_range: Option<Track<[f32; 2]>>,
    pub near_far: Option<Track<[f32; 2]>>,
    pub unknown: u32,
}

/// A scene node; its transform is relative to its parent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Node {
    pub name: String,
    /// An index into the nodes, always an earlier one; -1 for the root.
    pub parent: i32,
    pub position: Option<Track<[f32; 3]>>,
    /// i j k w.
    pub rotation: Option<Track<[f32; 4]>>,
    pub scale: Option<Track<[f32; 3]>>,
    /// Up to version 1.05.
    pub matrix: Option<[f32; 16]>,
    pub properties: String,
    pub attributes: Attributes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cas2Material {
    pub name: String,
    pub second_name: String,
    pub attributes: Attributes,
    pub surface: Cas2Surface,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cas2Surface {
    /// 3ds Max's own standard material.
    Standard(Box<Cas2Standard>),
    /// A DirectX shader material, CA's.
    Shader(Cas2Shader),
    /// A material type no file read has, unread.
    Unknown(u32, Vec<u8>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Standard {
    /// Ambient, diffuse, specular and self-illumination.
    pub colours: [Option<Track<[f32; 4]>>; 4],
    /// Opacity, glossiness, specular level and self-illumination.
    pub floats: [Option<Track<f32>>; 4],
    pub wire: u32,
    pub unknown: u32,
    pub maps: Vec<Cas2Map>,
    /// The bytes from the first map that is not a plain bitmap on: its layout, and so its length, is not known.
    pub unread: Vec<u8>,
}

/// A bitmap of a standard material.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Map {
    pub name: String,
    /// `Diffuse`, `Alpha`...
    pub slot: String,
    pub path: String,
    pub amount: Option<Track<f32>>,
    pub offset: Option<Track<[f32; 2]>>,
    pub tiling: Option<Track<[f32; 2]>>,
    pub angles: Option<Track<[f32; 3]>>,
    pub crop: Option<Track<[f32; 4]>>,
    /// The fields between those, in the file's order.
    pub unknown: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Shader {
    /// The `.fx` file on the author's machine.
    pub path: String,
    pub technique: u32,
    /// The shader's texture parameter (`t_albedo`) and the file.
    pub textures: Vec<(String, String)>,
    pub lights: Vec<(String, i32, i32)>,
    pub floats: Vec<Named<f32>>,
    pub ints: Vec<Named<i32>>,
    pub vec4s: Vec<Named<[f32; 4]>>,
    /// Before and after `vec4s`; zeros in every file read.
    pub unknown: [u32; 2],
}

/// The scene's time range in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Timeline {
    pub start: f32,
    pub end: f32,
    /// The rest of the chunk, unread: an ambient colour track and zeros.
    pub rest: Vec<u8>,
}

/// A chunk this reader does not know, whole but for its head; `at` is where its head starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2Chunk {
    pub kind: u32,
    pub at: usize,
    pub payload: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cas2File {
    pub version: f32,
    pub exporter: String,
    pub source: String,
    pub timeline: Cas2Timeline,
    /// A value a frame, -1 throughout in the files that have it: what it says is not known.
    pub frame_track: Option<Track<i32>>,
    pub cameras: Vec<Cas2Camera>,
    /// The rigid meshes.
    pub meshes: Vec<Cas2Mesh>,
    pub skinned: Vec<Cas2Skinned>,
    pub lines: Vec<Cas2Lines>,
    pub nodes: Vec<Cas2Node>,
    pub materials: Vec<Cas2Material>,
    pub other: Vec<Cas2Chunk>,
}

impl Cas2Node {
    /// The first keys of the position, the rotation (i j k w) and the scale; the identity's where a track is absent or empty.
    pub fn first_transform(&self) -> ([f32; 3], [f32; 4], [f32; 3]) {
        (
            first(&self.position).unwrap_or([0.0; 3]),
            first(&self.rotation).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            first(&self.scale).unwrap_or([1.0; 3]),
        )
    }
}

fn first<T: Copy>(t: &Option<Track<T>>) -> Option<T> {
    t.as_ref()?.values.first().copied()
}

format_reader!(Reader);

impl From<Short> for Cas2Error {
    fn from(s: Short) -> Self {
        Cas2Error(format!("truncated at {}", s.at))
    }
}

/// A track's value: how it reads, and the least it takes.
trait Value: Sized {
    const SIZE: usize;
    fn read(r: &mut Reader) -> Result<Self>;
}

impl Value for i32 {
    const SIZE: usize = 4;
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(r.i32()?)
    }
}

impl Value for f32 {
    const SIZE: usize = 4;
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(r.f32()?)
    }
}

impl<const N: usize> Value for [f32; N] {
    const SIZE: usize = 4 * N;
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(r.floats::<N>()?)
    }
}

/// The least bytes an item of a list takes: a count no file could hold is an error, not an allocation.
const STRING: usize = 2;
const NAMED: usize = STRING + 4;

impl Reader<'_> {
    fn string(&mut self) -> Result<String> {
        let n = usize::from(self.u16()?);
        Ok(String::from_utf16_lossy(&self.utf16(n)?))
    }

    fn list<T>(&mut self, min_item: usize, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let at = self.p;
        let n = self.count(min_item).map_err(|s| Cas2Error(format!("a list of {} bytes at {at}", s.need)))?;

        (0..n).map(|_| f(self)).collect()
    }

    fn values<T: Value>(&mut self) -> Result<Vec<T>> {
        self.list(T::SIZE, T::read)
    }

    fn track<T: Value>(&mut self, types: &[u32]) -> Result<Option<Track<T>>> {
        let at = self.p;
        if self.u32()? == 0 {
            return Ok(None);
        }

        let kind = self.u32()?;
        if !types.contains(&kind) {
            return Err(Cas2Error(format!("track type {kind} at {at}")));
        }

        let t = Track { kind, unknown: (self.u32()?, self.f32()?), keys: self.values()?, values: self.values()? };
        if t.keys.len() != t.values.len() {
            return Err(Cas2Error(format!("a track of {} keys and {} values at {at}", t.keys.len(), t.values.len())));
        }

        Ok(Some(t))
    }

    fn named<T: Value>(&mut self, kind: u32) -> Result<Vec<Named<T>>> {
        self.list(NAMED, |r| Ok((r.string()?, r.track(&[kind])?)))
    }

    fn attributes(&mut self, version: f32) -> Result<Attributes> {
        if version < 1.04 {
            return Ok(Attributes::default());
        }

        Ok(Attributes {
            strings: self.list(NAMED, |r| Ok((r.string()?, r.list(STRING, Self::string)?)))?,
            ints: self.named(8)?,
            floats: self.named(0)?,
            vec3s: self.named(3)?,
            vec4s: self.named(9)?,
        })
    }

    fn object(&mut self, version: f32) -> Result<Cas2Object> {
        Ok(Cas2Object {
            name: self.string()?,
            note: self.string()?,
            properties: self.string()?,
            id: self.u32()?,
            attributes: self.attributes(version)?,
            bounds: if version >= 1.13 { self.track(&[11])? } else { None },
        })
    }

    /// A mesh; a skinned one's vertices each have a [`Cas2Skin`] after them, which goes to `skin`.
    fn mesh(&mut self, version: f32, mut skin: Option<&mut Vec<Cas2Skin>>) -> Result<Cas2Mesh> {
        let mut m = Cas2Mesh {
            object: self.object(version)?,
            unknown: self.list(4, |r| Ok(r.u32()?))?,
            uv_channels: self.list(4, |r| Ok(r.u32()?))?,
            ..Default::default()
        };
        self.list(44, |r| {
            m.positions.push(r.floats()?);
            m.normals.push(r.floats()?);
            m.colours.push(r.floats()?);
            m.uvs.push(r.values()?);
            if version >= 1.03 && r.u32()? != 0 {
                return Err(Cas2Error(format!("vertex extras at {}", r.p - 4)));
            }

            if let Some(skin) = &mut skin {
                skin.push(Cas2Skin { bones: r.list(8, |r| Ok((r.u32()?, r.f32()?)))?, position: r.floats()?, normal: r.floats()? });
            }

            Ok(())
        })?;
        self.list(8, |r| {
            let faces = r.list(12, |r| Ok([r.u32()?, r.u32()?, r.u32()?]))?;
            m.groups.push((faces.len(), r.i32()?));
            m.faces.extend(faces);
            Ok(())
        })?;
        if let Some(f) = m.faces.iter().find(|f| f.iter().any(|&i| i as usize >= m.positions.len())) {
            return Err(Cas2Error(format!("face {f:?} of {} vertices", m.positions.len())));
        }

        m.flags = self.u32()?;
        Ok(m)
    }

    fn lines(&mut self, version: f32) -> Result<Cas2Lines> {
        Ok(Cas2Lines {
            object: self.object(version)?,
            lines: self.list(8, |r| Ok(Cas2Line { points: r.values()?, segments: r.list(8, |r| Ok([r.u32()?, r.u32()?]))? }))?,
            flags: self.u32()?,
        })
    }

    fn camera(&mut self, version: f32) -> Result<Cas2Camera> {
        Ok(Cas2Camera {
            object: self.object(version)?,
            aspect: self.f32()?,
            distance: self.track(&[0])?,
            field_of_view: self.track(&[0])?,
            unknown_range: self.track(&[1])?,
            near_far: self.track(&[1])?,
            unknown: self.u32()?,
        })
    }

    fn node(&mut self, version: f32) -> Result<Cas2Node> {
        Ok(Cas2Node {
            name: self.string()?,
            parent: self.i32()?,
            position: self.track(&[3])?,
            rotation: self.track(&[5, 6])?,
            scale: if version >= 1.15 { self.track(&[3])? } else { None },
            matrix: if version <= 1.05 { Some(self.floats()?) } else { None },
            properties: self.string()?,
            attributes: self.attributes(version)?,
        })
    }

    fn material(&mut self, version: f32) -> Result<Cas2Material> {
        let kind = self.u32()?;
        Ok(Cas2Material {
            name: self.string()?,
            second_name: self.string()?,
            attributes: self.attributes(version)?,
            surface: match kind {
                0 => Cas2Surface::Standard(Box::new(self.standard()?)),
                1 => Cas2Surface::Shader(self.shader()?),
                _ => Cas2Surface::Unknown(kind, self.rest()),
            },
        })
    }

    fn shader(&mut self) -> Result<Cas2Shader> {
        let mut s = Cas2Shader {
            path: self.string()?,
            technique: self.u32()?,
            textures: self.list(2 * STRING, |r| Ok((r.string()?, r.string()?)))?,
            lights: self.list(STRING + 8, |r| Ok((r.string()?, r.i32()?, r.i32()?)))?,
            floats: self.named(0)?,
            ints: self.named(8)?,
            ..Default::default()
        };
        s.unknown[0] = self.u32()?;
        s.vec4s = self.named(9)?;
        s.unknown[1] = self.u32()?;
        Ok(s)
    }

    fn standard(&mut self) -> Result<Cas2Standard> {
        let mut s = Cas2Standard::default();
        for c in &mut s.colours {
            *c = self.track(&[2])?;
        }

        for f in &mut s.floats {
            *f = self.track(&[0])?;
        }

        s.wire = self.u32()?;
        s.unknown = self.u32()?;
        for _ in 0..self.u32()? {
            let at = self.p;
            if let Ok(m) = self.bitmap() {
                s.maps.push(m);
            } else {
                self.p = at;
                s.unread = self.rest();
                break;
            }
        }

        Ok(s)
    }

    fn bitmap(&mut self) -> Result<Cas2Map> {
        let kind = self.u32()?;
        if kind != 1 {
            return Err(Cas2Error(format!("map type {kind}")));
        }

        let mut m = Cas2Map { unknown: vec![self.u32()?], name: self.string()?, slot: self.string()?, ..Default::default() };
        m.amount = self.track(&[0])?;
        m.unknown.extend([self.u32()?, self.u32()?]);
        m.offset = self.track(&[4])?;
        m.tiling = self.track(&[4])?;
        m.unknown.extend([self.u32()?, self.u32()?]);
        m.angles = self.track(&[3])?;
        m.path = self.string()?;
        for _ in 0..4 {
            m.unknown.push(self.u32()?);
        }

        m.crop = self.track(&[7])?;
        for _ in 0..3 {
            m.unknown.push(self.u32()?);
        }

        Ok(m)
    }

    /// The bytes left, taken.
    fn rest(&mut self) -> Vec<u8> {
        let out = self.b.get(self.p..).unwrap_or_default().to_vec();
        self.p = self.b.len();
        out
    }
}

/// Where chunk 1 has the number of chunks of a type.
const COUNTS: [(usize, u32, &str); 5] =
    [(2, 6, "cameras"), (3, 7, "meshes"), (6, 10, "skinned meshes"), (7, 11, "lines"), (9, 13, "materials")];

impl Cas2File {
    /// # Errors
    ///
    /// Not a CS2, a chunk that does not read to its end, a face without its vertices, no scene, a node before its parent, or fewer or more
    /// chunks than the file says it has.
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.get(..4) != Some(&[0x01, 0x32, 0x53, 0x43]) {
            return Err(Cas2Error("not a CS2".into()));
        }

        let mut out = Self::default();
        let mut counts = vec![];
        let mut p = 4;
        while p < b.len() {
            let mut r = Reader(ByteReader { b, p });
            let (size, kind) = (r.u32()? as usize, r.u32()?);
            let end = p.checked_add(size).filter(|&end| size >= 8 && end <= b.len());
            let end = end.ok_or_else(|| Cas2Error(format!("chunk at {p} of size {size}")))?;
            r.0.b = &b[..end];
            out.chunk(kind, p, &mut r, &mut counts).map_err(|e| Cas2Error(format!("chunk {kind} at {p}: {e}")))?;
            if r.p != end {
                return Err(Cas2Error(format!("chunk {kind} at {p} read to {} of {end}", r.p)));
            }

            p = end;
        }

        if let Some(i) = (0..out.nodes.len()).find(|&i| out.nodes[i].parent >= i as i32) {
            return Err(Cas2Error(format!("node {i} ({}) comes before its parent, {}", out.nodes[i].name, out.nodes[i].parent)));
        }

        // A file cut between two chunks still reads chunk by chunk.
        if out.nodes.is_empty() {
            return Err(Cas2Error("no scene".into()));
        }

        for (at, kind, what) in COUNTS {
            let have = match kind {
                6 => out.cameras.len(),
                7 => out.meshes.len(),
                10 => out.skinned.len(),
                11 => out.lines.len(),
                _ => out.materials.len(),
            };
            if let Some(&n) = counts.get(at)
                && n as usize != have
            {
                return Err(Cas2Error(format!("{have} {what} where the file says {n}")));
            }
        }

        Ok(out)
    }

    fn chunk(&mut self, kind: u32, at: usize, r: &mut Reader, counts: &mut Vec<u32>) -> Result<()> {
        let v = self.version;
        match kind {
            0 => {
                self.version = r.f32()?;
                self.exporter = r.string()?;
                self.source = r.string()?;
            }
            7 => self.meshes.push(r.mesh(v, None)?),
            12 => self.nodes = r.list(NAMED, |r| r.node(v))?,
            // No older file was read: what the other chunks held then is not known.
            _ if v < 1.15 => self.other.push(Cas2Chunk { kind, at, payload: r.rest() }),
            1 => {
                while r.left() > 0 {
                    counts.push(r.u32()?);
                }
            }
            2 => self.timeline = Cas2Timeline { start: r.f32()?, end: r.f32()?, rest: r.rest() },
            6 => self.cameras.push(r.camera(v)?),
            10 => {
                let mut skin = vec![];
                self.skinned.push(Cas2Skinned { mesh: r.mesh(v, Some(&mut skin))?, skin });
            }
            11 => self.lines.push(r.lines(v)?),
            13 => self.materials.push(r.material(v)?),
            22 => self.frame_track = r.track(&[8])?,
            _ => self.other.push(Cas2Chunk { kind, at, payload: r.rest() }),
        }

        Ok(())
    }
}
