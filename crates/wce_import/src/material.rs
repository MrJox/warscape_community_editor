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

/// What a material is on, which decides the shaders it can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Building,

    /// A weapon, a shield, a crest: nothing in it bends.
    Prop,

    /// A mesh that moves with bones.
    Skinned,
}

/// A texture of the shader: its slot in the model, and its name in the CS2.
type Slot = (TextureType, &'static str);

/// What a kind of material stores.
struct Shader {
    kind: MaterialType,

    /// Between the normal map and the specular one.
    extra: &'static [Slot],
    mask: bool,

    /// Its mask is of the skin's colours; there is no specular map.
    skin: bool,
    decal: bool,

    /// How often the second UV channel's texture repeats.
    tiles: bool,
    random_tiles: bool,
}

const PLAIN: Shader =
    Shader { kind: MaterialType::DefaultMaterial, extra: &[], mask: true, skin: false, decal: false, tiles: false, random_tiles: false };
const DIRT: &[Slot] = &[(TextureType::DecalDirtmap, "t_decal_dirtmap"), (TextureType::DecalDirtmask, "t_decal_dirtmask")];

const WEIGHTED: Shader = Shader { kind: MaterialType::Weighted, ..PLAIN };
const SKIN: Shader = Shader { kind: MaterialType::WeightedSkin, skin: true, ..PLAIN };

/// The materials there are, for a message.
const RIGID: &str = "default, tiled_dirtmap, ship_ambientmap, terrain_blend, decal, decal_dirtmap, dirtmap, unlit or projected_decal";
const SKINNED: &str = "weighted, weighted_dirtmap, weighted_decal, weighted_decal_dirtmap, weighted_skin, weighted_skin_dirtmap, \
     weighted_skin_decal, weighted_skin_decal_dirtmap or weighted_unlit";

/// The same shader for meshes with bones, or without: the one BOB would have refused.
fn other(name: &str, family: Family) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 5] = [
        ("default", "weighted"),
        ("dirtmap", "weighted_dirtmap"),
        ("decal", "weighted_decal"),
        ("decal_dirtmap", "weighted_decal_dirtmap"),
        ("unlit", "weighted_unlit"),
    ];
    if family == Family::Skinned {
        PAIRS.iter().find(|p| p.0 == name).map(|p| p.1)
    } else {
        PAIRS.iter().find(|p| p.1 == name).map(|p| p.0)
    }
}

fn weighted(name: &str) -> Option<Shader> {
    Some(match name {
        "" | "weighted" => WEIGHTED,
        "weighted_dirtmap" => Shader { kind: MaterialType::WeightedDirtmap, extra: DIRT, tiles: true, random_tiles: true, ..WEIGHTED },
        "weighted_decal" => Shader { kind: MaterialType::WeightedDecal, decal: true, ..WEIGHTED },
        "weighted_decal_dirtmap" => {
            Shader { kind: MaterialType::WeightedDecalDirtmap, extra: DIRT, decal: true, tiles: true, random_tiles: true, ..WEIGHTED }
        }
        "weighted_skin" => SKIN,
        "weighted_skin_dirtmap" => Shader { kind: MaterialType::WeightedSkinDirtmap, extra: DIRT, tiles: true, random_tiles: true, ..SKIN },
        "weighted_skin_decal" => Shader { kind: MaterialType::WeightedSkinDecal, decal: true, ..SKIN },
        "weighted_skin_decal_dirtmap" => {
            Shader { kind: MaterialType::WeightedSkinDecalDirtmap, extra: DIRT, decal: true, tiles: true, random_tiles: true, ..SKIN }
        }
        "weighted_unlit" => Shader { kind: MaterialType::WeightedUnlit, ..WEIGHTED },
        _ => return None,
    })
}

fn rigid(name: &str) -> Option<Shader> {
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

    /// Its triangles are not drawn: they are left out.
    pub ignored: bool,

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
pub fn material(source: &Cas2Material, folder: &str, family: Family, problems: &mut Vec<Problem>) -> Material {
    let name = if source.name.is_empty() { &source.second_name } else { &source.name };
    let wanted = source.attributes.strings.iter().find(|(k, _)| k == "rigid_material").and_then(|(_, v)| v.first());
    let wanted = wanted.map(|w| w.trim().to_ascii_lowercase()).unwrap_or_default();
    if wanted == "ignore" && family != Family::Building {
        return Material { ignored: true, ..Material::default() };
    }

    let (shaders, plain, whose, known): (fn(&str) -> Option<Shader>, _, _, _) = match family {
        Family::Building => (rigid, PLAIN, "buildings", RIGID),
        Family::Prop => (rigid, PLAIN, "meshes without bones", RIGID),
        Family::Skinned => (weighted, WEIGHTED, "meshes with bones", SKINNED),
    };
    let meant = shaders(&wanted).or_else(|| {
        let other = other(&wanted, family)?;
        problems.push(Problem::note(format!("material `{name}` is of the type {wanted}, which is not for {whose}: {other} is used")));
        shaders(other)
    });
    let shader = meant.unwrap_or_else(|| {
        problems.push(Problem::error(format!(
            "material `{name}` is of the type {wanted}, which {whose} can't have. Set its Rigid Material to {known}."
        )));
        plain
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
    if !matches!(shader.kind, MaterialType::Unlit | MaterialType::WeightedUnlit) {
        let normal = file("t_normal");
        let gloss = file("t_smoothness");
        for (missing, what) in [(normal.is_none(), "normal map (t_normal)"), (gloss.is_none(), "gloss map (t_smoothness)")] {
            if missing && ours {
                problems.push(Problem::warning(format!("material `{name}` has no {what}: it may look wrong in the light")));
            }
        }

        put(TextureType::Normal, normal, &["t_normal"]);
        let dirt = |put: &mut dyn FnMut(TextureType, Option<String>, &[&str])| {
            for &(slot, key) in shader.extra {
                put(slot, file(key), &[key]);
            }
        };
        if !shader.skin {
            dirt(&mut put);
            put(TextureType::Specular, file("t_specular_colour"), &["t_specular_colour"]);
        }

        if shader.mask {
            let slot = if shader.skin { TextureType::SkinMask } else { TextureType::Mask };
            let mask = file("t_mask1").map(|m| format!("{}_mask", base(&m)));

            // The game's own skins without one name this, which it has not. BOB makes no skin without a mask.
            put(slot, mask.or_else(|| shader.skin.then(|| "test_mask".to_owned())), &["t_mask1", "t_mask2", "t_mask3"]);
        }

        put(TextureType::GlossMap, gloss.map(|g| format!("{}_gloss_map", base(&g))), &["t_smoothness", "t_reflectivity"]);
        if shader.skin {
            dirt(&mut put);
        }

        if shader.decal {
            put(TextureType::DecalMask, file("t_decal_mask"), &["t_decal_mask"]);
            let [x, y, z, w] = value(&surface.vec4s, "vec4_uv_rect").unwrap_or([0.0, 0.0, 1.0, 1.0]);
            out.vec4s.push((0, Vector4::new(x, y, z, w)));
        }
    }

    let int = |key: &str| value(&surface.ints, key);
    let alpha = (0, int("i_alpha_mode").unwrap_or(-1));
    out.ints.push(alpha);
    if shader.random_tiles {
        out.ints.extend([(1, int("i_random_tile_u").unwrap_or(0)), (2, int("i_random_tile_v").unwrap_or(0))]);
        if family == Family::Skinned {
            out.ints.rotate_left(1);
        }
    }

    if shader.tiles {
        let float = |key: &str| value(&surface.floats, key).unwrap_or(1.0);
        out.floats.extend([(0, float("f_uv2_tile_interval_u")), (1, float("f_uv2_tile_interval_v"))]);
    }

    out
}
