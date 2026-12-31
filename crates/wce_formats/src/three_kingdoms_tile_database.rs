//! Three Kingdoms' tile database: binary in the packs, in the kit's layout (`terrain/tiles/<kind>/_tile_database/_settings.bin` and one
//! file a tile in `tiles/`), not compiled into one `tile_database.bin` (3K's `terrain2.pack` has one, a Warhammer leftover: its climates
//! are `emp`, `brt`, `dwf`, and it lists none of 3K's tiles). docs/formats/three_kingdoms_tile_database.md.
//!
//! [`ThreeKingdomsTileDatabase::read`] keeps every file as typed records that write back byte for byte, and gives rpfm's
//! [`TileDatabase`], the form the decompiler and the editor read. A 3K tile has one variation, the tile's own folder
//! (`terrain\tiles\battle\desert_dunes_infield\8x8_a\`); in rpfm's form it is a variation (`8x8_a`) of a tile at its parent folder, as
//! Attila's are, and the tiles of one parent are rows of their own (`find_tile_variation` picks the row that has the variation).

use std::collections::BTreeMap;

use rpfm_lib::files::tile_database::TileDatabase;
use rpfm_lib::files::tile_database::climate::Climate;
use rpfm_lib::files::tile_database::render_params::RenderParams;
use rpfm_lib::files::tile_database::texture::Texture;
use rpfm_lib::files::tile_database::tile::Tile;
use rpfm_lib::files::tile_database::tile_link::TileLink;
use rpfm_lib::files::tile_database::tile_link_target::TileLinkTarget;
use rpfm_lib::files::tile_database::tile_set::TileSet;
use rpfm_lib::files::tile_database::tile_variation::TileVariation;

use crate::bytes::{ByteReader, format_reader};

const SIGNATURE: &[u8; 8] = b"FASTBIN0";

/// The settings file of a database folder.
pub const SETTINGS_FILE: &str = "_settings.bin";

/// The folder of the tiles' files in a database folder.
pub const TILES_FOLDER: &str = "tiles/";

type R<T> = Result<T, String>;

format_reader!(Reader);

impl<'a> Reader<'a> {
    /// The reader past the signature.
    fn new(b: &'a [u8]) -> R<Self> {
        let mut r = Self(ByteReader::new(b));
        if r.take(8)? == SIGNATURE { Ok(r) } else { Err("not FASTBIN0".into()) }
    }

    /// A flag of 0 or 1; another byte, which would not be written back, is an error.
    fn bool(&mut self) -> R<bool> {
        match self.u8()? {
            v @ (0 | 1) => Ok(v == 1),
            v => Err(format!("a flag of {v} at {:#x}", self.p - 1)),
        }
    }

    fn str(&mut self) -> R<String> {
        let n = self.u16()? as usize;
        Ok(self.take(n)?.iter().map(|&b| char::from(b)).collect())
    }

    fn end(&self) -> R<()> {
        if self.left() == 0 { Ok(()) } else { Err(format!("{} bytes left", self.left())) }
    }
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn bool(&mut self, v: bool) {
        self.0.push(u8::from(v));
    }

    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    fn str(&mut self, s: &str) {
        let bytes: Vec<u8> = s.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect();
        self.u16(bytes.len() as u16);
        self.0.extend_from_slice(&bytes);
    }
}

/// A colour as the version stores it: three bytes (tile 7, variation 10), else three floats (0 to 255 both).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Colour {
    Bytes([u8; 3]),
    Floats([f32; 3]),
}

impl Colour {
    fn read(r: &mut Reader, bytes: bool) -> R<Self> {
        Ok(if bytes { Self::Bytes([r.u8()?, r.u8()?, r.u8()?]) } else { Self::Floats(r.floats()?) })
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Bytes(b) => b.iter().for_each(|&v| w.u8(v)),
            Self::Floats(f) => f.iter().for_each(|&v| w.f32(v)),
        }
    }

    /// This colour with these values, in its own storage (bytes rounded); unchanged when they are its own.
    pub fn with_rgb(&self, rgb: [f32; 3]) -> Self {
        if self.rgb() == rgb {
            return *self;
        }

        match self {
            Self::Bytes(_) => Self::Bytes(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8)),
            Self::Floats(_) => Self::Floats(rgb),
        }
    }

    pub fn rgb(&self) -> [f32; 3] {
        match self {
            Self::Bytes(b) => b.map(f32::from),
            Self::Floats(f) => *f,
        }
    }
}

/// A climate of the settings (version 7): no texture set or destruction climate any more; its textures are 3K's (version 9).
#[derive(Clone, Debug, PartialEq)]
pub struct ClimateRecord {
    pub version: u16,
    pub name: String,
    pub colour: [f32; 3],
    pub textures: Vec<TextureRecord>,
    /// Two floats after the textures (Attila's climate ends with the grass alpha addition and multiplier; unconfirmed).
    pub tail: [f32; 2],
}

/// A climate's texture (version 9): its name and seven floats (not Attila's eleven).
#[derive(Clone, Debug, PartialEq)]
pub struct TextureRecord {
    pub version: u16,
    pub name: String,
    pub values: [f32; 7],
}

/// A tile set of the settings (version 2).
#[derive(Clone, Debug, PartialEq)]
pub struct TileSetRecord {
    pub version: u16,
    pub name: String,
    pub linking_tile: String,
    /// After the linking tile: the battle database's u32 (0 in the release) before `link_as_set`; the campaign database's u16 before
    /// it and u16 after it (its `river_mouth` links as `generic_sea` between them). Which, [`Settings::campaign_layout`].
    pub after_linking: u32,
    pub link_as_set: String,
    pub after_link_as: u16,
    pub colour: [f32; 3],
    pub flag: u8,
}

/// `_settings.bin`: the database's version, its render and conversion parameters (kept as bytes: render version 13 and conversion
/// version 4, not decoded field by field), the climates and the tile sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub version: u16,
    pub params: Vec<u8>,
    pub climates: Vec<ClimateRecord>,
    pub tile_sets: Vec<TileSetRecord>,

    /// The tile sets as the campaign database writes them (a u16 either side of `link_as_set`) rather than the battle one's (a u32
    /// before it). Both are version 2 in settings version 1: told apart by which reads the file to its end.
    pub campaign_layout: bool,
}

fn read_climates(r: &mut Reader) -> R<Vec<ClimateRecord>> {
    let n = r.u32()?;
    let mut out = vec![];
    for _ in 0..n {
        let version = r.u16()?;
        if version != 7 {
            return Err(format!("climate version {version}"));
        }

        let name = r.str()?;
        let colour = r.floats()?;
        let mut textures = vec![];
        for _ in 0..r.u32()? {
            let version = r.u16()?;
            if version != 9 {
                return Err(format!("climate texture version {version}"));
            }

            textures.push(TextureRecord { version, name: r.str()?, values: r.floats()? });
        }

        out.push(ClimateRecord { version, name, colour, textures, tail: r.floats()? });
    }

    Ok(out)
}

fn read_tile_sets(r: &mut Reader, campaign: bool) -> R<Vec<TileSetRecord>> {
    let n = r.u32()?;
    let mut out = vec![];
    for _ in 0..n {
        let version = r.u16()?;
        if version != 2 {
            return Err(format!("tile set version {version}"));
        }

        out.push(TileSetRecord {
            version,
            name: r.str()?,
            linking_tile: r.str()?,
            after_linking: if campaign { u32::from(r.u16()?) } else { r.u32()? },
            link_as_set: r.str()?,
            after_link_as: if campaign { r.u16()? } else { 0 },
            colour: r.floats()?,
            flag: r.u8()?,
        });
    }

    Ok(out)
}

impl Settings {
    /// # Errors
    ///
    /// Not a `_settings.bin` of these versions.
    pub fn parse(bytes: &[u8]) -> R<Self> {
        let mut r = Reader::new(bytes)?;
        let version = r.u16()?;
        // The parameters are not decoded: the climates start at the first count followed by climates and tile sets that read to the end.
        let start = r.p;
        let mut why = String::from("no climates found");
        for at in start + 2..bytes.len().saturating_sub(6) {
            if bytes[at + 4..at + 6] != [7, 0] {
                continue;
            }

            for campaign_layout in [false, true] {
                let mut c = Reader(ByteReader { b: bytes, p: at });
                let read = read_climates(&mut c)
                    .and_then(|climates| Ok((climates, read_tile_sets(&mut c, campaign_layout)?)))
                    .and_then(|v| c.end().map(|()| v));
                match read {
                    Ok((climates, tile_sets)) => {
                        return Ok(Self { version, params: bytes[start..at].to_vec(), climates, tile_sets, campaign_layout });
                    }

                    Err(e) => why = e,
                }
            }
        }

        Err(format!("settings: {why}"))
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.0.extend_from_slice(SIGNATURE);
        w.u16(self.version);
        w.0.extend_from_slice(&self.params);
        w.u32(self.climates.len() as u32);
        for c in &self.climates {
            w.u16(c.version);
            w.str(&c.name);
            c.colour.iter().for_each(|&v| w.f32(v));
            w.u32(c.textures.len() as u32);
            for t in &c.textures {
                w.u16(t.version);
                w.str(&t.name);
                t.values.iter().for_each(|&v| w.f32(v));
            }

            c.tail.iter().for_each(|&v| w.f32(v));
        }

        w.u32(self.tile_sets.len() as u32);
        for s in &self.tile_sets {
            w.u16(s.version);
            w.str(&s.name);
            w.str(&s.linking_tile);
            if self.campaign_layout {
                w.u16(s.after_linking as u16);
                w.str(&s.link_as_set);
                w.u16(s.after_link_as);
            } else {
                w.u32(s.after_linking);
                w.str(&s.link_as_set);
            }
            s.colour.iter().for_each(|&v| w.f32(v));
            w.u8(s.flag);
        }

        w.0
    }

    /// The first four floats of the render parameters, in Attila's order (lf height, hf height, blend pixel scale, unit scale): the
    /// values (4000, 500, 1, 12 on the battle settings) read as Attila's do; the rest of version 13 is not decoded.
    pub fn render_floats(&self) -> Option<[f32; 4]> {
        let p = self.params.get(2..18)?;
        Some(std::array::from_fn(|i| f32::from_le_bytes([p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]])))
    }

    /// The render parameters' `vertical_offset`: their twelfth float (after lf / hf height, blend pixel scale, unit scale and seven
    /// mid-distance values; the battle settings' 20 and the campaign's 240 x unit scale 5 are the game's g_height_map_vertical_offset,
    /// by two RenderDoc captures).
    pub fn vertical_offset(&self) -> Option<f32> {
        let p = self.params.get(2 + 44..2 + 48)?;
        Some(f32::from_le_bytes([p[0], p[1], p[2], p[3]]))
    }
}

/// A variation of a tile (versions 8 to 10). Its texture set (version 2: a faction key and eight textures, `red0` .. `alpha1`) is
/// stored first.
#[derive(Clone, Debug, PartialEq)]
pub struct VariationRecord {
    pub version: u16,
    pub texture_set_version: u16,
    pub faction_key: String,
    pub textures: [String; 8],
    pub location: String,
    pub name: String,
    pub min_height: f32,
    pub scale: f32,
    pub normal_strength: f32,
    pub overlap_border_size: f32,
    pub raw_data_tri_density: u32,
    pub blend_common: String,
    pub index_common: String,
    pub normal_common: String,
    pub colour: Colour,
    pub requires_sea_in_infield: bool,
    pub shadow_camera_depth: f32,
    pub enable_sea_water_plane: bool,
    pub is_subterranean: bool,
    /// Version 9 on.
    pub fog_mask: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkTargetRecord {
    pub version: u16,
    pub tile_set: String,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkRecord {
    pub version: u16,
    pub link_set: String,
    pub x: i32,
    pub y: i32,
    pub base_x: i32,
    pub base_y: i32,
    pub is_entry: bool,
    pub blend_quads: Vec<u32>,
    pub blend_size: u32,
    pub no_offline_blend: bool,
    pub test: String,
}

/// A tile's file (`tiles/<set>_<name>.bin`, versions 5 to 7; the kit's XML of version 7 names the fields).
#[derive(Clone, Debug, PartialEq)]
pub struct TileRecord {
    pub version: u16,
    pub name: String,
    pub tile_set: String,
    pub mask: String,
    /// Version 6 on.
    pub nogo: Option<String>,
    pub width: u32,
    pub height: u32,
    pub colour: Colour,
    pub requires_infield_lodding: bool,
    pub random_rotatable: bool,
    pub custom_alpha_blend_texture: String,
    /// Kept as stored: the game's files have other bytes than 0 and 1 here (`'1'`, `'h'`: what was in the buffer), read as true.
    pub scalable: u8,
    pub encampable: u8,
    pub custom_blend_tile: String,
    pub variations: Vec<VariationRecord>,
    pub link_targets: Vec<LinkTargetRecord>,
    pub links: Vec<LinkRecord>,
    pub barbarian: bool,
    pub use_alt_lf: bool,
}

impl TileRecord {
    /// # Errors
    ///
    /// Not a tile file of these versions.
    pub fn parse(bytes: &[u8]) -> R<Self> {
        let mut r = Reader::new(bytes)?;
        let version = r.u16()?;
        if !(5..=7).contains(&version) {
            return Err(format!("tile version {version}"));
        }

        let (name, tile_set, mask) = (r.str()?, r.str()?, r.str()?);
        let nogo = if version >= 6 { Some(r.str()?) } else { None };
        let (width, height) = (r.u32()?, r.u32()?);
        let colour = Colour::read(&mut r, version >= 7)?;
        let (requires_infield_lodding, random_rotatable, custom_alpha_blend_texture) = (r.bool()?, r.bool()?, r.str()?);
        let (scalable, encampable, custom_blend_tile) = (r.u8()?, r.u8()?, r.str()?);

        let mut variations = vec![];
        for _ in 0..r.u32()? {
            let version = r.u16()?;
            if !(8..=10).contains(&version) {
                return Err(format!("variation version {version}"));
            }

            let texture_set_version = r.u16()?;
            let faction_key = r.str()?;
            let mut textures: [String; 8] = Default::default();
            for t in &mut textures {
                *t = r.str()?;
            }

            variations.push(VariationRecord {
                version,
                texture_set_version,
                faction_key,
                textures,
                location: r.str()?,
                name: r.str()?,
                min_height: r.f32()?,
                scale: r.f32()?,
                normal_strength: r.f32()?,
                overlap_border_size: r.f32()?,
                raw_data_tri_density: r.u32()?,
                blend_common: r.str()?,
                index_common: r.str()?,
                normal_common: r.str()?,
                colour: Colour::read(&mut r, version >= 10)?,
                requires_sea_in_infield: r.bool()?,
                shadow_camera_depth: r.f32()?,
                enable_sea_water_plane: r.bool()?,
                is_subterranean: r.bool()?,
                fog_mask: if version >= 9 { Some(r.str()?) } else { None },
            });
        }

        let mut link_targets = vec![];
        for _ in 0..r.u32()? {
            link_targets.push(LinkTargetRecord { version: r.u16()?, tile_set: r.str()?, x: r.i32()?, y: r.i32()? });
        }

        let mut links = vec![];
        for _ in 0..r.u32()? {
            let (version, link_set) = (r.u16()?, r.str()?);
            let (x, y, base_x, base_y, is_entry) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?, r.bool()?);
            let blend_quads = (0..r.u32()?).map(|_| r.u32()).collect::<Result<Vec<_>, _>>()?;
            links.push(LinkRecord {
                version,
                link_set,
                x,
                y,
                base_x,
                base_y,
                is_entry,
                blend_quads,
                blend_size: r.u32()?,
                no_offline_blend: r.bool()?,
                test: r.str()?,
            });
        }

        let (barbarian, use_alt_lf) = (r.bool()?, r.bool()?);
        r.end()?;
        Ok(Self {
            version,
            name,
            tile_set,
            mask,
            nogo,
            width,
            height,
            colour,
            requires_infield_lodding,
            random_rotatable,
            custom_alpha_blend_texture,
            scalable,
            encampable,
            custom_blend_tile,
            variations,
            link_targets,
            links,
            barbarian,
            use_alt_lf,
        })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.0.extend_from_slice(SIGNATURE);
        w.u16(self.version);
        w.str(&self.name);
        w.str(&self.tile_set);
        w.str(&self.mask);
        if let Some(n) = &self.nogo {
            w.str(n);
        }

        w.u32(self.width);
        w.u32(self.height);
        self.colour.write(&mut w);
        w.bool(self.requires_infield_lodding);
        w.bool(self.random_rotatable);
        w.str(&self.custom_alpha_blend_texture);
        w.u8(self.scalable);
        w.u8(self.encampable);
        w.str(&self.custom_blend_tile);

        w.u32(self.variations.len() as u32);
        for v in &self.variations {
            w.u16(v.version);
            w.u16(v.texture_set_version);
            w.str(&v.faction_key);
            v.textures.iter().for_each(|t| w.str(t));
            w.str(&v.location);
            w.str(&v.name);
            for f in [v.min_height, v.scale, v.normal_strength, v.overlap_border_size] {
                w.f32(f);
            }

            w.u32(v.raw_data_tri_density);
            w.str(&v.blend_common);
            w.str(&v.index_common);
            w.str(&v.normal_common);
            v.colour.write(&mut w);
            w.bool(v.requires_sea_in_infield);
            w.f32(v.shadow_camera_depth);
            w.bool(v.enable_sea_water_plane);
            w.bool(v.is_subterranean);
            if let Some(f) = &v.fog_mask {
                w.str(f);
            }
        }

        w.u32(self.link_targets.len() as u32);
        for t in &self.link_targets {
            w.u16(t.version);
            w.str(&t.tile_set);
            w.i32(t.x);
            w.i32(t.y);
        }

        w.u32(self.links.len() as u32);
        for l in &self.links {
            w.u16(l.version);
            w.str(&l.link_set);
            for v in [l.x, l.y, l.base_x, l.base_y] {
                w.i32(v);
            }

            w.bool(l.is_entry);
            w.u32(l.blend_quads.len() as u32);
            l.blend_quads.iter().for_each(|&q| w.u32(q));
            w.u32(l.blend_size);
            w.bool(l.no_offline_blend);
            w.str(&l.test);
        }

        w.bool(self.barbarian);
        w.bool(self.use_alt_lf);
        w.0
    }

    /// The tile in rpfm's form: a tile at its variation's parent folder, the variation named by its last folder.
    pub fn to_rpfm(&self) -> Tile {
        let mut t = Tile::default();
        t.set_serialise_version(3);
        let first = self.variations.first();
        let folder = first.map(|v| v.location.trim_end_matches('\\').to_owned()).unwrap_or_default();
        let (parent, _) = folder.rsplit_once('\\').unwrap_or((&folder, ""));
        t.set_location(parent.to_owned());
        t.set_tile_set(self.tile_set.clone());
        t.set_mask(self.mask.clone());
        t.set_width(self.width);
        t.set_height(self.height);
        let [r, g, b] = self.colour.rgb();
        t.set_red(r);
        t.set_green(g);
        t.set_blue(b);
        t.set_requires_infield_lodding(self.requires_infield_lodding);
        t.set_random_rotatable(self.random_rotatable);
        t.set_custom_alpha_blend_texture(self.custom_alpha_blend_texture.clone());
        t.set_scalable(self.scalable != 0);
        t.set_encampable(self.encampable != 0);
        t.set_custom_blend_tile(self.custom_blend_tile.clone());

        if let Some(v) = first {
            t.set_texture_red(v.textures[0].clone());
            t.set_texture_green(v.textures[1].clone());
            t.set_texture_blue(v.textures[2].clone());
            t.set_texture_alpha(v.textures[3].clone());
        }

        t.set_variations(
            self.variations
                .iter()
                .map(|v| {
                    let mut x = TileVariation::default();
                    x.set_serialise_version(2);
                    let folder = v.location.trim_end_matches('\\');
                    x.set_location(folder.rsplit_once('\\').map_or(folder, |(_, last)| last).to_owned());
                    x.set_min_height(v.min_height);
                    x.set_scale(v.scale);
                    x.set_normal_strength(v.normal_strength);
                    x.set_overlap_border_size(v.overlap_border_size);
                    x.set_raw_data_tri_density(v.raw_data_tri_density);
                    x.set_blend_common(v.blend_common.clone());
                    x.set_index_common(v.index_common.clone());
                    x.set_normal_common(v.normal_common.clone());
                    let [r, g, b] = v.colour.rgb();
                    x.set_red(r);
                    x.set_green(g);
                    x.set_blue(b);
                    x.set_barbarian(self.barbarian);
                    x
                })
                .collect(),
        );
        t.set_link_targets(
            self.link_targets
                .iter()
                .map(|l| {
                    let mut x = TileLinkTarget::default();
                    x.set_serialise_version(l.version);
                    x.set_tile_set(l.tile_set.clone());
                    x.set_x(l.x);
                    x.set_y(l.y);
                    x
                })
                .collect(),
        );
        t.set_links(
            self.links
                .iter()
                .map(|l| {
                    let mut x = TileLink::default();
                    x.set_serialise_version(l.version);
                    x.set_link_set(l.link_set.clone());
                    x.set_x(l.x);
                    x.set_y(l.y);
                    x.set_base_x(l.base_x);
                    x.set_base_y(l.base_y);
                    x.set_is_entry(l.is_entry);
                    x.set_blend_quads(l.blend_quads.clone());
                    x.set_blend_size(l.blend_size);
                    x.set_no_offline_blend(l.no_offline_blend);
                    x.set_test(l.test.clone());
                    x
                })
                .collect(),
        );
        t
    }
}

/// A database folder of Three Kingdoms and the files it was read from.
#[derive(Clone, Debug)]
pub struct ThreeKingdomsTileDatabase {
    /// The database as rpfm's: the tiles in their files' name order.
    pub database: TileDatabase,
    pub settings: Settings,

    /// The tiles by file name (`desert_dunes_infield_8x8_a.bin`).
    pub tiles: BTreeMap<String, TileRecord>,
}

impl ThreeKingdomsTileDatabase {
    /// The folder of a kind's database (`battle`, `campaign`) in the packs.
    pub fn folder(kind: &str) -> String {
        format!("terrain/tiles/{kind}/_tile_database/")
    }

    /// The database of the settings file and the tiles' files (by name).
    ///
    /// # Errors
    ///
    /// The settings or a tile do not read.
    pub fn read(settings: &[u8], tiles: &BTreeMap<String, Vec<u8>>) -> R<Self> {
        let settings = Settings::parse(settings)?;
        let tiles = tiles
            .iter()
            .map(|(name, bytes)| TileRecord::parse(bytes).map(|t| (name.clone(), t)).map_err(|e| format!("{name}: {e}")))
            .collect::<R<BTreeMap<_, _>>>()?;
        let mut db = TileDatabase::default();
        db.set_serialise_version(1);
        let mut rp = RenderParams::default();
        rp.set_serialise_version(13);
        if let Some([lf, hf, blend, unit]) = settings.render_floats() {
            rp.set_lf_height(lf);
            rp.set_hf_height(hf);
            rp.set_blend_pixel_scale(blend);
            rp.set_unit_scale(unit);
        }

        if let Some(offset) = settings.vertical_offset() {
            rp.set_vertical_offset(offset);
        }

        db.set_render_params(rp);
        db.set_climates(
            settings
                .climates
                .iter()
                .map(|c| {
                    let mut x = Climate::default();
                    x.set_serialise_version(c.version);
                    x.set_name(c.name.clone());
                    x.set_red(c.colour[0]);
                    x.set_green(c.colour[1]);
                    x.set_blue(c.colour[2]);
                    x.set_textures(
                        c.textures
                            .iter()
                            .map(|t| {
                                let mut y = Texture::default();
                                y.set_serialise_version(t.version);
                                y.set_name(t.name.clone());
                                y
                            })
                            .collect(),
                    );
                    x.set_grass_alpha_add(c.tail[0]);
                    x.set_grass_alpha_mul(c.tail[1]);
                    x
                })
                .collect(),
        );
        db.set_tile_sets(
            settings
                .tile_sets
                .iter()
                .map(|s| {
                    let mut x = TileSet::default();
                    x.set_serialise_version(s.version);
                    x.set_name(s.name.clone());
                    x.set_linking_tile(s.linking_tile.clone());
                    x.set_link_as_set(s.link_as_set.clone());
                    x.set_red(s.colour[0]);
                    x.set_green(s.colour[1]);
                    x.set_blue(s.colour[2]);
                    x
                })
                .collect(),
        );
        db.set_tiles(tiles.values().map(TileRecord::to_rpfm).collect());
        Ok(Self { database: db, settings, tiles })
    }

    /// The database of a kind (`battle`, `campaign`) in the game's files: `read` reads one, `list` gives those under a folder with an
    /// extension.
    ///
    /// # Errors
    ///
    /// The folder has no settings, or a file does not read.
    pub fn from_files(read: &dyn Fn(&str) -> R<Vec<u8>>, list: &dyn Fn(&str, &str) -> Vec<String>, kind: &str) -> R<Self> {
        let folder = Self::folder(kind);
        let settings = read(&format!("{folder}{SETTINGS_FILE}"))?;
        let tiles_folder = format!("{folder}{TILES_FOLDER}");
        let mut tiles = BTreeMap::new();
        for path in list(&tiles_folder, ".bin") {
            let name = &path[tiles_folder.len()..];
            if !name.contains('/') {
                tiles.insert(name.to_owned(), read(&path)?);
            }
        }

        Self::read(&settings, &tiles).map_err(|e| format!("{folder}: {e}"))
    }

    /// The file of the tile whose variation is `folder` (`terrain/tiles/battle/<set>/<name>`), with what rpfm's form of the tile (an
    /// edited entry merged in) holds: every field of [`TileRecord::to_rpfm`]. Everything else (3K's own fields, the texture set's
    /// faction and last four textures) stays as read, so an unedited tile writes back byte for byte. Returns the file's name
    /// (`<set>_<name>.bin`) and bytes.
    ///
    /// # Errors
    ///
    /// No tile of the database has the folder, or the file can't hold the entry (a text that is not Latin-1).
    pub fn with_tile(&self, folder: &str, tile: &Tile) -> R<(String, Vec<u8>)> {
        let want = folder.trim_end_matches(['/', '\\']).replace('/', "\\").to_lowercase();
        let (name, record) = self
            .tiles
            .iter()
            .find(|(_, t)| t.variations.iter().any(|v| v.location.trim_end_matches('\\').to_lowercase() == want))
            .ok_or_else(|| format!("no tile of the database has {folder}"))?;
        let mut r = record.clone();
        r.tile_set = tile.tile_set().clone();
        r.mask = tile.mask().clone();
        r.width = *tile.width();
        r.height = *tile.height();
        r.colour = r.colour.with_rgb([*tile.red(), *tile.green(), *tile.blue()]);
        r.requires_infield_lodding = *tile.requires_infield_lodding();
        r.random_rotatable = *tile.random_rotatable();
        r.custom_alpha_blend_texture = tile.custom_alpha_blend_texture().clone();
        // a raw byte as stored: rewritten only when the flag changes
        if (r.scalable != 0) != *tile.scalable() {
            r.scalable = u8::from(*tile.scalable());
        }

        if (r.encampable != 0) != *tile.encampable() {
            r.encampable = u8::from(*tile.encampable());
        }

        r.custom_blend_tile = tile.custom_blend_tile().clone();
        let last = want.rsplit('\\').next().unwrap_or_default().to_owned();
        if let Some(v) = r.variations.iter_mut().find(|v| v.location.trim_end_matches('\\').to_lowercase() == want)
            && let Some(x) = tile.variations().iter().find(|x| x.location().eq_ignore_ascii_case(&last))
        {
            r.barbarian = *x.barbarian();
            for (t, now) in v.textures.iter_mut().zip([tile.texture_red(), tile.texture_green(), tile.texture_blue(), tile.texture_alpha()])
            {
                t.clone_from(now);
            }

            v.min_height = *x.min_height();
            v.scale = *x.scale();
            v.normal_strength = *x.normal_strength();
            v.overlap_border_size = *x.overlap_border_size();
            v.raw_data_tri_density = *x.raw_data_tri_density();
            v.blend_common = x.blend_common().clone();
            v.index_common = x.index_common().clone();
            v.normal_common = x.normal_common().clone();
            v.colour = v.colour.with_rgb([*x.red(), *x.green(), *x.blue()]);
        }

        r.link_targets = tile
            .link_targets()
            .iter()
            .map(|t| LinkTargetRecord { version: *t.serialise_version(), tile_set: t.tile_set().clone(), x: *t.x(), y: *t.y() })
            .collect();
        r.links = tile
            .links()
            .iter()
            .map(|l| {
                let mut link = LinkRecord {
                    version: *l.serialise_version(),
                    link_set: l.link_set().clone(),
                    x: *l.x(),
                    y: *l.y(),
                    base_x: *l.base_x(),
                    base_y: *l.base_y(),
                    is_entry: *l.is_entry(),
                    blend_quads: vec![],
                    blend_size: *l.blend_size(),
                    no_offline_blend: *l.no_offline_blend(),
                    test: l.test().clone(),
                };
                // An entry's XML has no place for the quads: those of the link as read.
                let same = record.links.iter().find(|o| LinkRecord { blend_quads: vec![], ..(*o).clone() } == link);
                link.blend_quads = same.map_or_else(|| l.blend_quads().clone(), |o| o.blend_quads.clone());
                link
            })
            .collect();

        let bytes = r.write();
        if TileRecord::parse(&bytes).as_ref() != Ok(&r) {
            return Err(format!("{name} can't hold the entry of {folder}: a text that is too long or has letters outside Latin-1"));
        }

        Ok((name.clone(), bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = "terrain/tiles/battle/plains/8x8_a";

    /// A tile with a texture set, a target and two links, the first with blend quads.
    fn record() -> TileRecord {
        let link = |x: i32, blend_quads: Vec<u32>| LinkRecord {
            version: 1,
            link_set: "plains".into(),
            x,
            y: 8,
            base_x: x,
            base_y: 7,
            is_entry: false,
            blend_quads,
            blend_size: 2,
            no_offline_blend: false,
            test: "TLT_EQUALS".into(),
        };
        TileRecord {
            version: 7,
            name: "8x8_a".into(),
            tile_set: "plains".into(),
            mask: String::new(),
            nogo: Some("nogo".into()),
            width: 8,
            height: 8,
            colour: Colour::Bytes([1, 2, 3]),
            requires_infield_lodding: true,
            random_rotatable: false,
            custom_alpha_blend_texture: String::new(),
            scalable: b'h',
            encampable: 1,
            custom_blend_tile: String::new(),
            variations: vec![VariationRecord {
                version: 10,
                texture_set_version: 2,
                faction_key: "faction".into(),
                textures: std::array::from_fn(|i| format!("texture{i}")),
                location: r"terrain\tiles\battle\plains\8x8_a\".into(),
                name: "8x8_a".into(),
                min_height: 0.0,
                scale: 150.0,
                normal_strength: 2.0,
                overlap_border_size: 1.0,
                raw_data_tri_density: 4,
                blend_common: String::new(),
                index_common: String::new(),
                normal_common: String::new(),
                colour: Colour::Bytes([4, 5, 6]),
                requires_sea_in_infield: false,
                shadow_camera_depth: 100.0,
                enable_sea_water_plane: false,
                is_subterranean: false,
                fog_mask: Some(String::new()),
            }],
            link_targets: vec![LinkTargetRecord { version: 1, tile_set: "plains".into(), x: 0, y: 0 }],
            links: vec![link(0, vec![9, 10]), link(1, vec![])],
            barbarian: false,
            use_alt_lf: true,
        }
    }

    fn database(tile: &TileRecord) -> ThreeKingdomsTileDatabase {
        let climate = ClimateRecord { version: 7, name: "temperate".into(), colour: [0.0; 3], textures: vec![], tail: [0.0; 2] };
        let settings = Settings { version: 1, params: vec![0; 60], climates: vec![climate], tile_sets: vec![], campaign_layout: false };
        ThreeKingdomsTileDatabase::read(&settings.write(), &BTreeMap::from([("plains_8x8_a.bin".to_owned(), tile.write())])).expect("reads")
    }

    #[test]
    fn an_unedited_tile_writes_back() {
        let db = database(&record());
        let mut tile = db.database.tiles()[0].clone();
        assert_eq!(db.with_tile(FOLDER, &tile).unwrap(), ("plains_8x8_a.bin".to_owned(), record().write()));

        // As its entry's XML has it: without the links' blend quads.
        tile.links_mut().iter_mut().for_each(|l| _ = l.set_blend_quads(vec![]));
        assert_eq!(db.with_tile(FOLDER, &tile).unwrap().1, record().write());
    }

    /// The links, the link targets, the tile set, the textures and `barbarian` of an edited entry are written.
    #[test]
    fn an_edited_entry_is_written() {
        let db = database(&record());
        let mut tile = db.database.tiles()[0].clone();
        let mut want = record();

        tile.set_tile_set("river".into());
        want.tile_set = "river".into();
        tile.set_texture_green("mud".into());
        want.variations[0].textures[1] = "mud".into();
        tile.variations_mut()[0].set_barbarian(true);
        want.barbarian = true;
        tile.link_targets_mut()[0].set_tile_set("river".into());
        want.link_targets[0].tile_set = "river".into();
        tile.links_mut()[1].set_test("TLT_NOT_EQUALS".into());
        want.links[1].test = "TLT_NOT_EQUALS".into();
        let mut added = tile.links()[1].clone();
        added.set_x(3);
        tile.links_mut().push(added);
        want.links.push(LinkRecord { x: 3, ..want.links[1].clone() });

        let bytes = db.with_tile(FOLDER, &tile).unwrap().1;
        assert_eq!(TileRecord::parse(&bytes).unwrap(), want);

        tile.set_tile_set("\u{6cb3}".into());
        assert!(db.with_tile(FOLDER, &tile).is_err(), "a text the file can't hold");
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let bytes = record().write();
        for n in 0..bytes.len() {
            assert!(TileRecord::parse(&bytes[..n]).is_err(), "{n} bytes");
        }

        // The last byte is `use_alt_lf`.
        let mut odd = bytes.clone();
        *odd.last_mut().unwrap() = 7;
        assert!(TileRecord::parse(&odd).unwrap_err().contains("a flag of 7"));
    }
}
