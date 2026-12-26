//! Files the game reads as they are: checked before they are copied into a project.

use std::io::Cursor;
use std::path::Path;

use rpfm_lib::files::cs2_parsed::Cs2Parsed;
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_formats::anim::Animation;
use wce_formats::dds_decode::dds_info;
use wce_formats::image_containers::DdsFile;
use wce_formats::rigid_model;

use crate::names;
use crate::problem::Problem;
use crate::texture::read_back;

/// The endings of their names.
pub const ENDINGS: [&str; 4] = ["dds", "rigid_model_v2", "anim", "cs2.parsed"];

/// The folder of the game a file goes in, by the folders it is in: what is below `working_data`, or from one of the game's own folders on.
pub fn target(path: &Path) -> Option<String> {
    if let Some(inner) = names::below(path, "working_data") {
        return Some(names::folder(&inner));
    }

    let parts = names::parts(path.parent()?);
    let last = |folders: &[&str]| parts.iter().rposition(|p| folders.iter().any(|f| p.eq_ignore_ascii_case(f)));
    let at = last(&["variantmeshes", "rigidmodels", "battleterrain"]).or_else(|| last(&["animations", "terrain", "ui"]))?;
    Some(names::folder(&parts[at..].join("/")))
}

/// What is wrong with a file, by its ending.
pub fn check(ending: &str, bytes: &[u8]) -> Vec<Problem> {
    let broken = |e: String| vec![Problem::error(format!("it is damaged or cut short ({e}). Get it again."))];
    match ending {
        "dds" => {
            let file = match DdsFile::parse(bytes) {
                Ok(file) => file,
                Err(e) => return broken(e.0),
            };
            let (w, h) = (file.width(), file.height());
            if dds_info(bytes).format.is_empty() {
                return vec![Problem::warning("the editor can't show its format, so it wasn't checked: look at it in the game")];
            }

            if let Err(e) = read_back(bytes) {
                return broken(e);
            }

            let mut out = vec![];
            if !w.is_multiple_of(4) || !h.is_multiple_of(4) {
                out.push(Problem::error(format!("it is {w} x {h} pixels: both have to be multiples of 4. Resize it.")));
            }

            if file.mip_count() <= 1 && w.max(h) > 4 {
                out.push(Problem::warning("it has no smaller sizes (mipmaps): it will flicker in the distance"));
            }

            out
        }

        "rigid_model_v2" => {
            let version = bytes.get(4..8).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            if !bytes.starts_with(b"RMV2") {
                return broken("not a rigid model".to_owned());
            }

            if version > 6 {
                return vec![Problem::error(format!("it is a model of a later game (version {version}). Export it for this one."))];
            }

            match rigid_model::decode(bytes) {
                Ok(_) => vec![],
                Err(e) => broken(e),
            }
        }

        "anim" => match Animation::decode(bytes, usize::MAX) {
            Some(_) => vec![],
            None => broken("not an animation this game reads".to_owned()),
        },

        "cs2.parsed" => match Cs2Parsed::decode(&mut Cursor::new(bytes), &Some(DecodeableExtraData::default())) {
            Ok(_) => vec![],
            Err(e) => {
                vec![Problem::error(format!("the editor can't read it ({e}): it is damaged, or has something in it that isn't known"))]
            }
        },

        other => vec![Problem::error(format!("a .{other} file can't be checked"))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folders_say_where_a_file_goes() {
        let t = |p: &str| target(Path::new(p));
        assert_eq!(t("kit/working_data/RigidModels/Buildings/x/a.dds").as_deref(), Some("rigidmodels/buildings/x"));
        assert_eq!(t("terrain/mine/VariantMeshes/_VariantModels/man/a.dds").as_deref(), Some("variantmeshes/_variantmodels/man"));
        assert_eq!(t("out/animations/rome2/a.anim").as_deref(), Some("animations/rome2"));
        assert_eq!(t("Downloads/a.dds"), None);
    }
}
