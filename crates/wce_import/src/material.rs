//! A CS2 material as a model stores it: the shader, its textures and parameters.
//!
//! The material's attribute `rigid_material` names the shader; the kit's `Rigid_Materials.xml` has the names, and what each one stores was
//! read from BOB's output for the same building with each of them (docs/re/bob_assets.md).

use nalgebra::Vector4;
use rpfm_lib::files::rigidmodel::materials::{MaterialType, TextureType};
use wce_formats::cas2::{Cas2Material, Cas2Shader, Cas2Surface, Named};
use wce_formats::texture_convert::TextureRole;

use crate::names;
use crate::problem::Problem;
use crate::wanted::Stored;

/// A texture of the shader: its slot in the model, and its name in the CS2.
type Slot = (TextureType, &'static str);

/// What a kind of material stores.
struct Shader {
    kind: MaterialType,

    /// Between the normal map and the specular one.
    extra: &'static [Slot],
    mask: bool,
    decal: bool,

    /// How often the second UV channel's texture repeats.
    tiles: bool,
    random_tiles: bool,
}

const PLAIN: Shader =
    Shader { kind: MaterialType::DefaultMaterial, extra: &[], mask: true, decal: false, tiles: false, random_tiles: false };
const DIRT: &[Slot] = &[(TextureType::DecalDirtmap, "t_decal_dirtmap"), (TextureType::DecalDirtmask, "t_decal_dirtmask")];

/// The materials there are, for a message.
const KNOWN: &str = "default, tiled_dirtmap, ship_ambientmap, terrain_blend, decal, decal_dirtmap, dirtmap, unlit or projected_decal";

fn shader(name: &str) -> Option<Shader> {
    Some(match name {
        "" | "default" => PLAIN,
        "tiled_dirtmap" => Shader {
            kind: MaterialType::TiledDirtmap,
            extra: &[(TextureType::TilingDirtUV2, "t_dirtmap_uv2"), (TextureType::DirtAlphaMask, "t_alpha_mask")],
            tiles: true,
            ..PLAIN
        },
        "ship_ambientmap" => {
            Shader { kind: MaterialType::StandardAmbient, extra: &[(TextureType::AmbientOcclusion, "t_ambient_occlusion_uv2")], ..PLAIN }
        }
        "terrain_blend" => Shader { kind: MaterialType::TerrainBlend, mask: false, ..PLAIN },
        "decal" => Shader { kind: MaterialType::Decal, decal: true, ..PLAIN },
        "decal_dirtmap" => Shader { kind: MaterialType::DecalDirtmap, extra: DIRT, decal: true, tiles: true, random_tiles: true, ..PLAIN },
        "dirtmap" => Shader { kind: MaterialType::Dirtmap, extra: DIRT, tiles: true, random_tiles: true, ..PLAIN },
        "unlit" => Shader { kind: MaterialType::Unlit, ..PLAIN },
        "projected_decal" => Shader { kind: MaterialType::ProjectedDecalV3, ..PLAIN },
        _ => return None,
    })
}

/// A material, ready to be stored.
#[derive(Clone, Debug, Default)]
pub struct Material {
    pub kind: MaterialType,

    /// Each slot's file, a path of the game.
    pub textures: Vec<(TextureType, String)>,
    pub floats: Vec<(i32, f32)>,
    pub ints: Vec<(i32, i32)>,
    pub vec4s: Vec<(i32, Vector4<f32>)>,

    /// A projected decal's textures: their path without `_diffuse.dds` and the like.
    pub decal: String,

    /// Where the CS2 says its textures are.
    pub stored: Vec<Stored>,
}

/// What the shader reads a texture as.
fn role(key: &str) -> TextureRole {
    match key {
        "t_normal" => TextureRole::Normal,
        "t_specular_colour" => TextureRole::Specular,
        "t_albedo" | "t_ambient_occlusion_uv2" | "t_dirtmap_uv2" | "t_decal_dirtmap" => TextureRole::Colour,
        _ => TextureRole::Data,
    }
}

/// A texture's name in the game, from its path on the artist's machine.
fn stem(path: &str) -> Option<String> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = names::split(file).0;
    (!stem.trim().is_empty()).then(|| names::game_name(stem))
}

/// The name without its last part (`_gloss`).
fn base(stem: &str) -> &str {
    stem.rsplit_once('_').map_or(stem, |s| s.0)
}

fn value<T: Copy>(list: &[Named<T>], name: &str) -> Option<T> {
    list.iter().find(|(n, _)| n == name)?.1.as_ref()?.values.first().copied()
}

/// A material for a model whose textures are in the game's folder `folder`. What is wrong with it goes to `problems`; the material is as
/// much of it as there is.
pub fn material(source: &Cas2Material, folder: &str, problems: &mut Vec<Problem>) -> Material {
    let name = if source.name.is_empty() { &source.second_name } else { &source.name };
    let wanted = source.attributes.strings.iter().find(|(k, _)| k == "rigid_material").and_then(|(_, v)| v.first());
    let wanted = wanted.map(|w| w.trim().to_ascii_lowercase()).unwrap_or_default();
    let shader = shader(&wanted).unwrap_or_else(|| {
        problems.push(Problem::error(format!(
            "material `{name}` is of the type {wanted}, which buildings can't have. Set its Rigid Material to {KNOWN}."
        )));
        PLAIN
    });

    let empty = Cas2Shader::default();
    let surface = match &source.surface {
        Cas2Surface::Shader(s) => s,
        Cas2Surface::Standard(_) | Cas2Surface::Unknown(..) => {
            problems.push(Problem::error(format!(
                "material `{name}` is no game material: it has no textures the game can use. Give it the kit's DirectX shader \
                 (standard_lighting_R2_3.fx), or in Blender the add-on's."
            )));
            &empty
        }
    };
    let ours = matches!(source.surface, Cas2Surface::Shader(_));
    let file = |key: &str| surface.textures.iter().find(|(k, _)| k == key).and_then(|(_, path)| stem(path));
    let path = |stem: &str| names::join(folder, &format!("{stem}.dds"));
    let from = |game: String, keys: &[&str]| {
        let paths = keys.iter().filter_map(|key| surface.textures.iter().find(|(k, p)| k == key && stem(p).is_some()));
        Stored { game, role: keys.first().map(|k| role(k)), paths: paths.map(|(_, p)| p.clone()).collect() }
    };
    let mut out = Material { kind: shader.kind, ..Material::default() };
    let albedo = file("t_albedo");
    if albedo.is_none() && ours {
        problems.push(Problem::error(format!("material `{name}` has no diffuse texture (t_albedo). Choose one in it.")));
    }

    if shader.kind == MaterialType::ProjectedDecalV3 {
        out.decal = albedo.map(|a| names::join(folder, a.strip_suffix("_diffuse").unwrap_or(&a))).unwrap_or_default();
        if !out.decal.is_empty() {
            out.stored.push(from(format!("{}_diffuse.dds", out.decal), &["t_albedo"]));

            // The game finds the others by the first one's name.
            let others = ["_normal", "_parallax"].map(|end| format!("{}{end}.dds", out.decal));
            let normal = file("t_normal").map(|n| path(&n)).filter(|n| others.contains(n));
            out.stored.extend(normal.map(|n| from(n, &["t_normal"])));
        }

        return out;
    }

    let mut put = |slot: TextureType, stem: Option<String>, keys: &[&str]| {
        if let Some(game) = stem.map(|s| path(&s)) {
            out.stored.push(from(game.clone(), keys));
            out.textures.push((slot, game));
        }
    };
    put(TextureType::Diffuse, albedo, &["t_albedo"]);
    if shader.kind != MaterialType::Unlit {
        let normal = file("t_normal");
        let gloss = file("t_smoothness");
        for (missing, what) in [(normal.is_none(), "normal map (t_normal)"), (gloss.is_none(), "gloss map (t_smoothness)")] {
            if missing && ours {
                problems.push(Problem::warning(format!("material `{name}` has no {what}: it may look wrong in the light")));
            }
        }

        put(TextureType::Normal, normal, &["t_normal"]);
        for &(slot, key) in shader.extra {
            put(slot, file(key), &[key]);
        }

        put(TextureType::Specular, file("t_specular_colour"), &["t_specular_colour"]);
        if shader.mask {
            put(TextureType::Mask, file("t_mask1").map(|m| format!("{}_mask", base(&m))), &["t_mask1", "t_mask2", "t_mask3"]);
        }

        put(TextureType::GlossMap, gloss.map(|g| format!("{}_gloss_map", base(&g))), &["t_smoothness", "t_reflectivity"]);
        if shader.decal {
            put(TextureType::DecalMask, file("t_decal_mask"), &["t_decal_mask"]);
            let [x, y, z, w] = value(&surface.vec4s, "vec4_uv_rect").unwrap_or([0.0, 0.0, 1.0, 1.0]);
            out.vec4s.push((0, Vector4::new(x, y, z, w)));
        }
    }

    let int = |key: &str| value(&surface.ints, key);
    out.ints.push((0, int("i_alpha_mode").unwrap_or(-1)));
    if shader.random_tiles {
        out.ints.extend([(1, int("i_random_tile_u").unwrap_or(0)), (2, int("i_random_tile_v").unwrap_or(0))]);
    }

    if shader.tiles {
        let float = |key: &str| value(&surface.floats, key).unwrap_or(1.0);
        out.floats.extend([(0, float("f_uv2_tile_interval_u")), (1, float("f_uv2_tile_interval_v"))]);
    }

    out
}
