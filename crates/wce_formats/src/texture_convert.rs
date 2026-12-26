//! An artist's textures (`.tga`) to the game's `.dds`, as BOB makes them: the end of a file's name says what it holds, which channels go
//! where, how it is compressed and how its smaller sizes are averaged. The rules and how they were found: `docs/re/bob_assets.md`.

use crate::dds_decode::Rgba8Image;
use crate::dxt_encode::{DxtFormat, encode};
use crate::image_containers::DdsFile;

/// What a texture holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureRole {
    /// `_diffuse`, `_ao`: colour, with holes where alpha is under half.
    Colour,

    /// `_diffuse_ab`: colour that blends, multiplied by its alpha.
    Blended,

    /// `_diffuse_alpha_data`: colour, with something else in alpha.
    ColourAndData,

    /// `_specular`.
    Specular,

    /// `_gloss` and `_level`, in the red and green of one `_gloss_map`.
    Gloss,

    /// `_mask1`, `_mask2` and `_mask3`, in the red, green and blue of one `_mask`.
    Mask,

    /// `_normal`, `_packed_normal`: x in alpha and y in green.
    Normal,

    /// `_parallax`: the height (red) in alpha, green, and alpha in blue.
    Parallax,

    /// `_dirtmask`, `_decalmask`, `_weight_map` and the like: four channels, each its own.
    Data,

    /// `_density`.
    Density,

    /// Any other name: colour without alpha.
    Plain,
}

const DATA: [&str; 11] = [
    "_dirty_map",
    "_weight_map",
    "_wound_map",
    "_dirtmask",
    "_dirt",
    "_decaldirtmask",
    "_decaldirtmap",
    "_decalmask",
    "_colormask",
    "_colormask2",
    "_colormask3",
];

/// What a file is, by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureName {
    pub role: TextureRole,

    /// Which of the role's [`TextureRole::parts`] the file is.
    pub part: usize,

    /// The name of the game's texture, without its extension.
    pub output: String,
}

impl TextureName {
    /// From a file's name without its extension.
    pub fn of(stem: &str) -> Self {
        let lower = stem.to_ascii_lowercase();
        for role in [TextureRole::Gloss, TextureRole::Mask] {
            if let Some(part) = role.parts().iter().position(|p| lower.ends_with(p)) {
                let base = &stem[..stem.len() - role.parts()[part].len()];
                let output = format!("{base}{}", if role == TextureRole::Gloss { "_gloss_map" } else { "_mask" });
                return Self { role, part, output };
            }
        }

        let ends = |names: &[&str]| names.iter().any(|n| lower.ends_with(n));
        let role = if ends(&["_diffuse", "_ao"]) {
            TextureRole::Colour
        } else if ends(&["_diffuse_ab"]) {
            TextureRole::Blended
        } else if ends(&["_diffuse_alpha_data"]) {
            TextureRole::ColourAndData
        } else if ends(&["_specular"]) {
            TextureRole::Specular
        } else if ends(&["_normal"]) {
            TextureRole::Normal
        } else if ends(&["_parallax"]) {
            TextureRole::Parallax
        } else if ends(&["_density"]) {
            TextureRole::Density
        } else if ends(&DATA) {
            TextureRole::Data
        } else {
            TextureRole::Plain
        };
        Self { role, part: 0, output: stem.to_owned() }
    }
}

/// How the pixels are compressed, before the image is looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compression {
    /// Alpha is ignored.
    Dxt1,

    /// Pixels with alpha under 128 are clear.
    Dxt1WithHoles,

    /// DXT1 for an image that is opaque everywhere, otherwise DXT3.
    Dxt1OrDxt3,

    /// DXT1 for an image that is opaque everywhere, otherwise DXT5.
    Dxt1OrDxt5,
    Dxt3,
    Dxt5,
}

/// The settings of a conversion. [`TextureRole::options`] has BOB's.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TextureOptions {
    pub compression: Compression,

    /// The smaller sizes average the colours raised to this power. (Alpha, and normals, are averaged as they are.)
    pub power: f32,

    /// Colours are multiplied by their alpha, as amounts of light.
    pub premultiply: bool,

    /// The smaller sizes stop before 1 x 1.
    pub short_chain: bool,

    /// Leaves out the largest sizes, down to one that fits in this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
}

/// A display's: averages amounts of light.
pub const LIGHT: f32 = 2.2;

/// What BOB's `NeedGammaCorrection` does with its usual compressor: the average is darker than of the numbers themselves. The game's own
/// colour textures have it, so the importer does the same.
pub const DARKER: f32 = 1.0 / 2.2;

impl TextureRole {
    pub const ALL: [Self; 11] = [
        Self::Colour,
        Self::Blended,
        Self::ColourAndData,
        Self::Specular,
        Self::Gloss,
        Self::Mask,
        Self::Normal,
        Self::Parallax,
        Self::Data,
        Self::Density,
        Self::Plain,
    ];

    /// The ends of the names of the files that go in one texture; empty when it is a single file.
    pub fn parts(self) -> &'static [&'static str] {
        match self {
            Self::Gloss => &["_gloss", "_level"],
            Self::Mask => &["_mask1", "_mask2", "_mask3"],
            _ => &[],
        }
    }

    /// BOB's settings for it, from the kit's `raw_data/rules.bob`.
    pub fn options(self) -> TextureOptions {
        let (compression, power) = match self {
            Self::Colour => (Compression::Dxt1WithHoles, DARKER),
            Self::Specular => (Compression::Dxt1, DARKER),
            Self::Gloss | Self::Plain => (Compression::Dxt1, LIGHT),
            Self::Density => (Compression::Dxt1OrDxt3, LIGHT),
            Self::Blended | Self::ColourAndData | Self::Mask | Self::Normal | Self::Parallax | Self::Data => (Compression::Dxt5, LIGHT),
        };
        TextureOptions {
            compression,
            power,
            premultiply: self == Self::Blended,
            short_chain: matches!(self, Self::Gloss | Self::Blended | Self::ColourAndData),
            max_size: None,
        }
    }
}

/// Why images can't become a texture.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TextureError {
    #[error("the image is {0} x {1} pixels: both have to be multiples of 4")]
    Size(u32, u32),

    #[error("the images are not the same size: {0} x {1} and {2} x {3} pixels")]
    Sizes(u32, u32, u32, u32),

    #[error("the image that ends in {0} is missing")]
    Missing(&'static str),
}

/// One size of a texture: red, green, blue and alpha from 0 to 255, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[f32; 4]>,
}

impl Level {
    /// Half the size. An odd size's pixels count by how much of them a new pixel covers.
    fn half(&self) -> Self {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));

        // For each new pixel of a side, the old ones it covers and their shares.
        let shares = |old: usize, new: usize| -> Vec<Vec<(usize, f32)>> {
            let scale = old as f32 / new as f32;
            let cover = |i: usize| {
                let (from, to) = (i as f32 * scale, (i + 1) as f32 * scale);
                let pixels = from as usize..(to.ceil() as usize).min(old);
                pixels.map(|p| (p, (to.min((p + 1) as f32) - from.max(p as f32)) / scale)).filter(|s| s.1 > 1e-4).collect()
            };
            (0..new).map(cover).collect()
        };
        let (across, down) = (shares(self.w, w), shares(self.h, h));
        let mut px = Vec::with_capacity(w * h);
        for ys in &down {
            for xs in &across {
                let mut sum = [0.0f32; 4];
                for &(y, wy) in ys {
                    for &(x, wx) in xs {
                        let c = &self.px[y * self.w + x];
                        (0..4).for_each(|k| sum[k] += c[k] * wx * wy);
                    }
                }

                px.push(sum);
            }
        }

        Self { w, h, px }
    }
}

fn normalize(c: &mut [f32; 4]) {
    let v: [f32; 3] = std::array::from_fn(|k| c[k] / 127.5 - 1.0);
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 {
        (0..3).for_each(|k| c[k] = (v[k] / len + 1.0) * 127.5);
    }
}

/// The role's images as one, its channels where the game reads them. (A normal's come later: its three are needed for the averages.)
fn combine(role: TextureRole, images: &[Option<&Rgba8Image>]) -> Result<Level, TextureError> {
    let parts = role.parts();
    let given: Vec<&Rgba8Image> = images.iter().copied().flatten().collect();
    let Some(first) = given.first() else { return Err(TextureError::Missing(parts.first().copied().unwrap_or(".tga"))) };
    if let Some(i) = given.iter().find(|i| (i.w, i.h) != (first.w, first.h)) {
        return Err(TextureError::Sizes(first.w, first.h, i.w, i.h));
    }

    if first.w == 0 || first.h == 0 || !first.w.is_multiple_of(4) || !first.h.is_multiple_of(4) {
        return Err(TextureError::Size(first.w, first.h));
    }

    let part = |i: usize| images.get(i).copied().flatten();
    if role == TextureRole::Gloss
        && let Some(i) = (0..parts.len()).find(|&i| part(i).is_none())
    {
        return Err(TextureError::Missing(parts[i]));
    }

    let (w, h) = (first.w as usize, first.h as usize);
    let at = |image: Option<&Rgba8Image>, i: usize, channel: usize| image.map_or(0.0, |m| f32::from(m.px[i * 4 + channel]));
    let pixel = |i: usize| -> [f32; 4] {
        match role {
            TextureRole::Gloss => [at(part(0), i, 0), at(part(1), i, 1), 0.0, 255.0],
            TextureRole::Mask => [at(part(0), i, 0), at(part(1), i, 0), at(part(2), i, 0), 1.0],
            TextureRole::Parallax => [255.0, at(part(0), i, 1), at(part(0), i, 3), at(part(0), i, 0)],
            _ => std::array::from_fn(|k| at(part(0), i, k)),
        }
    };
    Ok(Level { w, h, px: (0..w * h).map(pixel).collect() })
}

/// The format an image gets.
fn format_of(compression: Compression, image: &Level) -> DxtFormat {
    let opaque = || image.px.iter().all(|c| c[3] >= 255.0);
    match compression {
        Compression::Dxt1 | Compression::Dxt1WithHoles => DxtFormat::Dxt1,
        Compression::Dxt1OrDxt3 if opaque() => DxtFormat::Dxt1,
        Compression::Dxt1OrDxt5 if opaque() => DxtFormat::Dxt1,
        Compression::Dxt3 | Compression::Dxt1OrDxt3 => DxtFormat::Dxt3,
        Compression::Dxt5 | Compression::Dxt1OrDxt5 => DxtFormat::Dxt5,
    }
}

/// Makes the `share` of the pixels with the most alpha opaque, the rest clear: leaves and nets stay as dense in the distance as they are
/// near, where the average's own alpha would thin or fill them.
fn keep_holes(level: &mut Level, share: f64) {
    let opaque = (share * level.px.len() as f64).round() as usize;
    let mut order: Vec<usize> = (0..level.px.len()).collect();
    order.sort_by(|&a, &b| level.px[b][3].total_cmp(&level.px[a][3]));
    for (rank, i) in order.into_iter().enumerate() {
        level.px[i][3] = if rank < opaque { 255.0 } else { 0.0 };
    }
}

/// Every size of the texture before its compression, largest first, and the format it gets.
///
/// # Errors
///
/// An image is missing, its size isn't a multiple of 4, or the images' sizes differ.
pub fn levels(
    role: TextureRole,
    images: &[Option<&Rgba8Image>],
    options: &TextureOptions,
) -> Result<(DxtFormat, Vec<Level>), TextureError> {
    let mut level = combine(role, images)?;
    let format = format_of(options.compression, &level);
    let normal = role == TextureRole::Normal;
    let share = level.px.iter().filter(|c| c[3] >= 128.0).count() as f64 / level.px.len() as f64;
    if options.compression == Compression::Dxt1 {
        level.px.iter_mut().for_each(|c| c[3] = 255.0);
    }

    // Colours are kept as what is averaged, from 0 to 1; a normal as it is.
    if !normal {
        for c in &mut level.px {
            (0..3).for_each(|k| c[k] = (c[k] / 255.0).powf(options.power));
            if options.premultiply {
                let by = (c[3] / 255.0).powf(options.power / LIGHT);
                (0..3).for_each(|k| c[k] *= by);
            }
        }
    }

    let full = level.w.max(level.h).ilog2() as usize + 1;
    let count = if options.short_chain { (full - 1).max(1) } else { full };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        if normal {
            level.px.iter_mut().for_each(normalize);
        }

        let last = i + 1 == count;
        if last || options.max_size.is_none_or(|m| level.w.max(level.h) <= m as usize) {
            let mut done = level.clone();
            for c in &mut done.px {
                if normal {
                    *c = [255.0, c[1], 0.0, c[0]];
                } else {
                    (0..3).for_each(|k| c[k] = 255.0 * c[k].powf(1.0 / options.power));
                }
            }

            if options.compression == Compression::Dxt1WithHoles {
                keep_holes(&mut done, share);
            }

            out.push(done);
        }

        if !last {
            level = level.half();
        }
    }

    Ok((format, out))
}

/// The game's texture from the images of a role, in the order of its [`TextureRole::parts`]. A mask that isn't there counts as black.
///
/// # Errors
///
/// As [`levels`].
pub fn convert(role: TextureRole, images: &[Option<&Rgba8Image>], options: &TextureOptions) -> Result<DdsFile, TextureError> {
    let (format, levels) = levels(role, images, options)?;
    let sizes: Vec<Vec<u8>> = levels.iter().map(|l| encode(&l.px, l.w, l.h, format)).collect();
    let mut dds = DdsFile::default();
    let h = &mut dds.header;
    h[0] = 124;

    // Caps, height, width, pixel format, mip count, linear size.
    h[1] = 0x000A_1007;
    h[2] = levels[0].h as u32;
    h[3] = levels[0].w as u32;
    h[4] = sizes[0].len() as u32;
    h[6] = levels.len() as u32;
    h[18] = 32;

    // A four character code; on normals also the bit NVIDIA's tools mark them with.
    h[19] = if role == TextureRole::Normal { 0x8000_0004 } else { 4 };
    h[20] = u32::from_le_bytes(format.fourcc());

    // Complex, texture, mipmap.
    h[26] = 0x0040_1008;
    dds.payload = sizes.concat();
    Ok(dds)
}
