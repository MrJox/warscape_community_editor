//! Textures: an artist's `.tga` files to one `.dds`.

use wce_formats::dds_decode::{Rgba8Image, dds_decode_mip};
use wce_formats::image_containers::{DdsFile, TgaFile};
use wce_formats::texture_convert::{Compression, DARKER, LIGHT, TextureError, TextureOptions, TextureRole, convert};

use crate::problem::Problem;
use crate::rules::Values;
use crate::settings::TextureSettings;

/// The `_level` of a gloss map without one: the middle of the kit's own (33 of them, whose medians go from 23 to 244).
const NO_LEVEL: u8 = 60;

/// A game file larger than this gets a warning. A 4096 x 4096 DXT5 texture is 21 MB.
const HEAVY: usize = 16 << 20;

/// The options `rules.bob` gives a texture of a role.
pub fn options(role: TextureRole, rules: &Values) -> (TextureOptions, Vec<Problem>) {
    let mut out = role.options();
    let mut problems = vec![];
    if let Some(format) = rules.get("CompressionFormat") {
        out.compression = match format.trim().to_ascii_lowercase().as_str() {
            "dxt1" => Compression::Dxt1,
            "dxt1a" | "dxt1_or_dxt1a" => Compression::Dxt1WithHoles,
            "dxt1_or_dxt3" => Compression::Dxt1OrDxt3,
            "dxt1_or_dxt5" => Compression::Dxt1OrDxt5,
            "dxt3" => Compression::Dxt3,
            "dxt5" | "dxt5n" => Compression::Dxt5,
            other => {
                problems.push(Problem::warning(format!(
                    "its rules.bob asks for the format '{other}', which isn't known: the usual one is used"
                )));
                out.compression
            }
        };
    }

    // `docs/re/bob_assets.md`: how the smaller sizes are averaged depends on the compressor.
    let ati = rules.get("Compressor").is_some_and(|c| c.eq_ignore_ascii_case("ati"));
    out.power = match (ati, rules.on("NeedGammaCorrection")) {
        (true, true) | (false, false) => LIGHT,
        (true, false) => 1.0,
        (false, true) => DARKER,
    };
    out.short_chain = ati;
    out.premultiply = rules.on("PremultipliedAlpha");
    if let Some(size) = rules.get("MaxSize") {
        out.max_size = size.parse().ok().filter(|&s| s > 0);
    }

    (out, problems)
}

/// Makes the texture of the files of its parts (None: there is no such file).
///
/// # Errors
///
/// What keeps it from being made.
pub fn make(files: &[Option<(&str, &[u8])>], settings: &TextureSettings) -> Result<(Vec<u8>, Vec<Problem>), Vec<Problem>> {
    let role = settings.role;
    let mut problems = vec![];
    let mut images: Vec<Option<Rgba8Image>> = vec![];
    for file in files {
        let image = file.map(|(name, bytes)| {
            let image = TgaFile::parse(bytes).and_then(|t| t.decode());
            image.map_err(|e| Problem::error(format!("{name}: {}. Save it again as an uncompressed 24 or 32 bit TGA.", e.0)))
        });
        match image.transpose() {
            Ok(image) => images.push(image),
            Err(p) => {
                problems.push(p);
                images.push(None);
            }
        }
    }

    if problems.iter().any(Problem::blocks) {
        return Err(problems);
    }

    let parts = role.parts();
    images.resize_with(parts.len().max(1), || None);
    if role == TextureRole::Gloss
        && let [Some(gloss), level @ None] = &mut images[..]
    {
        *level = Some(Rgba8Image { w: gloss.w, h: gloss.h, px: vec![NO_LEVEL; gloss.px.len()] });
        problems.push(Problem::note("no level map (`_level.tga`) beside the gloss map: a middling shine is used"));
    }

    if role == TextureRole::Mask {
        let missing: Vec<&str> = (0..3).filter(|&i| images[i].is_none()).map(|i| parts[i]).collect();
        if !missing.is_empty() && missing.len() < 3 {
            let text = format!("no {} beside it: that faction colour won't show", missing.join(" and "));
            problems.push(Problem::warning(text));
        }
    }

    if matches!(role, TextureRole::Colour | TextureRole::Blended)
        && settings.options.compression != Compression::Dxt1
        && images[0].as_ref().is_some_and(|i| i.px.chunks_exact(4).all(|c| c[3] == 0))
    {
        problems.push(Problem::warning("its alpha channel is black all over: the game will show nothing. Save it without alpha."));
    }

    let given: Vec<Option<&Rgba8Image>> = images.iter().map(Option::as_ref).collect();
    let dds = match convert(role, &given, &settings.options) {
        Ok(dds) => dds.write(),
        Err(e) => {
            let help = match e {
                TextureError::Size(..) => ". Resize it.",
                TextureError::Sizes(..) => ". Make them the same.",
                TextureError::Missing(_) => ". Put it beside the others.",
            };
            problems.push(Problem::error(format!("{e}{help}")));
            return Err(problems);
        }
    };

    if dds.len() > HEAVY {
        let text = format!("it makes a game file of {} MB. Give it a largest size unless it is seen from very near.", dds.len() >> 20);
        problems.push(Problem::warning(text));
    }

    match read_back(&dds) {
        Ok(()) => Ok((dds, problems)),
        Err(e) => {
            problems.push(Problem::error(format!("the texture made from it can't be read back ({e}): please report this")));
            Err(problems)
        }
    }
}

/// Reads every size of a texture as the editor does.
pub(crate) fn read_back(dds: &[u8]) -> Result<(), String> {
    let file = DdsFile::parse(dds).map_err(|e| e.0)?;
    for mip in 0..file.mip_count().max(1) {
        let image = dds_decode_mip(dds, mip)?;
        if (image.w, image.h) != ((file.width() >> mip).max(1), (file.height() >> mip).max(1)) {
            return Err(format!("size {mip} is {} x {}", image.w, image.h));
        }
    }

    Ok(())
}
