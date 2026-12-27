//! Sample map: randomly picked building models on a flat ground, so that environments can be judged on something with shape. This is the
//! weather tool's default view; it publishes into the shared `RenderScene` like any document.
//!
//! A building is a folder of pieces; `<name>_pieceNN_destruct01` is each piece's intact state. Piece placement nodes in
//! `<name>_tech.cs2.parsed` are identity in every file checked, so the pieces are drawn at the origin of the building (docs/re/renderer.md). The
//! meshes' file bounds are in the building's frame (the renderer adds each mesh's pivot to its vertices).

use std::collections::BTreeMap;

use rpfm_lib::files::rigidmodel::materials::{MaterialType, TextureType};
use rpfm_lib::files::rigidmodel::vertices::VertexFormat;
use wce_foundation::game::GameProfile;
use wce_foundation::math::{Float3, Float4x4, translation};
use wce_foundation::std_random::{Mt19937, shuffle};
use wce_scene::render_scene::{DocumentId, LayerId, MeshInstance, Payload, RenderScene, SourceRef, Terrain};
use wce_vfs::files::Files;

pub const BUILDINGS: &str = "rigidmodels/buildings/";

/// The ground's texture, the first the game has: grass, Three Kingdoms' its temperate one.
const GROUNDS: [&str; 2] = ["terrain/textures/battle/default/grass/0_su_diffuse.dds", "terrain/textures/battle/tem_grass0_base_colour.dds"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SampleMapResult {
    pub buildings: usize,

    /// Footprint of the grid, tallest building as y.
    pub bounds_min: Float3,
    pub bounds_max: Float3,

    /// Grid centre (x, 0, z) of building i + 1, where its pieces were placed.
    pub centres: Vec<Float3>,
    pub errors: Vec<String>,
}

struct PieceInfo {
    path: String,
    bmin: Float3,
    bmax: Float3,
}

fn min3(a: Float3, b: Float3) -> Float3 {
    Float3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn max3(a: Float3, b: Float3) -> Float3 {
    Float3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

const EMPTY_MIN: Float3 = Float3 { x: 1e30, y: 1e30, z: 1e30 };
const EMPTY_MAX: Float3 = Float3 { x: -1e30, y: -1e30, z: -1e30 };

/// A piece is usable when the renderer can draw it (the version the model cache reads): standard meshes of the static vertex format in LOD 0. Its bounds are the file's mesh boxes.
fn piece_info(files: &dyn Files, path: &str, errors: &mut Vec<String>) -> Option<PieceInfo> {
    let model = files.read(path).and_then(|bytes| wce_formats::rigid_model::decode(&bytes).map_err(|error| error.to_string()));
    let model = match model {
        // Nothing the game draws (versions 1 and 3): not a piece, not an error either.
        Ok(model) if wce_formats::rigid_model::placeholder_version(*model.version()) => return None,
        Ok(model) if !wce_formats::rigid_model::drawn_version(*model.version()) => {
            errors.push(format!("{path}: rmv2: version {} (expected 5 to 8)", model.version()));
            return None;
        }

        Ok(model) if !model.lods().is_empty() => model,
        Ok(_) => {
            errors.push(format!("{path}: no LODs"));
            return None;
        }

        Err(error) => {
            errors.push(format!("{path}: {error}"));
            return None;
        }
    };

    // The Three Kingdoms building folders also contain untextured blockouts, including a gate and whole city blocks.
    // A companion .wsmodel can supply a material even if the rigid model has no colour texture of its own.
    let needs_colour = files.game().is_some_and(|g| g.key == GameProfile::THREE_KINGDOMS.key)
        && !path.strip_suffix(".rigid_model_v2").is_some_and(|stem| files.exists(&format!("{stem}.wsmodel")));
    let mut out = PieceInfo { path: path.to_owned(), bmin: EMPTY_MIN, bmax: EMPTY_MAX };
    let mut any = false;
    for block in model.lods()[0].mesh_blocks() {
        let (mesh, material) = (block.mesh(), block.material());
        if *mesh.material_type() != MaterialType::DefaultMaterial
            || *material.vertex_format() != VertexFormat::Static
            || mesh.vertices().is_empty()
            || mesh.indices().is_empty()
        {
            continue;
        }

        if needs_colour
            && !material
                .textures()
                .iter()
                .any(|t| matches!(*t.tex_type(), TextureType::Diffuse | TextureType::BaseColor) && !t.path().is_empty())
        {
            continue;
        }

        let (lo, hi) = (mesh.min_bb(), mesh.max_bb());
        out.bmin = min3(out.bmin, Float3::new(lo.x, lo.y, lo.z));
        out.bmax = max3(out.bmax, Float3::new(hi.x, hi.y, hi.z));
        any = true;
    }

    any.then_some(out)
}

/// Three Kingdoms keeps ships, mountains, test blocks and individual roof and wall pieces in the building folders.
/// On the sample map each model stands on its own. Use gates, towers and market buildings that need no surrounding prefab.
fn sample_building_3k(folder: &str) -> bool {
    let Some(name) = folder.strip_prefix("3k_") else { return false };
    name.starts_with("citygate_")
        || name == "citywall_towerfreestanding"
        || name == "prop_city_bamboo_watermill"
        || name.starts_with("globalprop_market_")
        || name.starts_with("prop_global_market_")
        || name.starts_with("prop_global_military_tent_")
        || name.starts_with("prop_global_well_")
}

/// Fills `layer` (cleared first) with the ground and up to `count` houses chosen by `seed` from the building folders under `prefix`; returns
/// what it placed.
pub fn publish_sample_map(
    files: &dyn Files,
    scene: &mut RenderScene,
    layer: LayerId,
    doc: DocumentId,
    seed: u32,
    count: usize,
    prefix: &str,
) -> SampleMapResult {
    let mut res = SampleMapResult::default();
    scene.clear_layer(layer);
    let texture = GROUNDS.into_iter().find(|t| files.exists(t)).unwrap_or(GROUNDS[0]);
    let ground = Terrain::flat(1000.0, texture, 8.0);
    scene.add(layer, Float4x4::IDENTITY, Payload::Terrain(ground), SourceRef { doc, item: 0 });

    let sample_3k = prefix == BUILDINGS && files.game().is_some_and(|g| g.key == GameProfile::THREE_KINGDOMS.key);
    let mut folders = BTreeMap::<String, Vec<String>>::new();
    for p in files.list(prefix, ".rigid_model_v2") {
        let slash = p.rfind('/').unwrap_or(0);
        if sample_3k && !sample_building_3k(p[..slash].rsplit('/').next().unwrap_or_default()) {
            continue;
        }

        let file = &p[slash + 1..];
        // The intact standing piece only: no other level, no animation mesh (`_destruct01_anim`), a two-state piece closed.
        let stem = file.strip_suffix(".rigid_model_v2").unwrap_or(file);
        if (file.contains("destruct") && !file.contains("destruct01")) || stem.ends_with("_anim") || stem.ends_with("_open") {
            continue;
        }

        folders.entry(p[..slash].to_owned()).or_default().push(p.clone());
    }

    let mut names = folders.keys().cloned().collect::<Vec<_>>();
    if names.is_empty() {
        return res;
    }

    shuffle(&mut names, &mut Mt19937::new(seed));
    names.truncate(count * 3);

    struct Building {
        pieces: Vec<PieceInfo>,
        bmin: Float3,
        bmax: Float3,
    }

    let mut picked = vec![];
    for n in &names {
        if picked.len() >= count {
            break;
        }

        let mut b = Building { pieces: vec![], bmin: EMPTY_MIN, bmax: EMPTY_MAX };
        for path in &folders[n] {
            let Some(piece) = piece_info(files, path, &mut res.errors) else { continue };
            b.bmin = min3(b.bmin, piece.bmin);
            b.bmax = max3(b.bmax, piece.bmax);
            b.pieces.push(piece);
        }

        if b.pieces.is_empty() {
            continue;
        }

        // House-sized only.
        let ext = b.bmax - b.bmin;
        if ext.x < 2.0 || ext.z < 2.0 || ext.x > 80.0 || ext.z > 80.0 || ext.y < 1.5 {
            continue;
        }

        picked.push(b);
    }

    // Grid layout with spacing from the largest footprint.
    let cell = picked.iter().fold(0.0f32, |cell, b| cell.max(b.bmax.x - b.bmin.x).max(b.bmax.z - b.bmin.z)) + 4.0;
    let side = (picked.len() as f64).sqrt().ceil() as usize;
    res.bounds_min = EMPTY_MIN;
    res.bounds_max = EMPTY_MAX;
    for (i, b) in picked.iter().enumerate() {
        let cx = ((i % side) as f32 - (side - 1) as f32 * 0.5) * cell;
        let cz = ((i / side) as f32 - (side - 1) as f32 * 0.5) * cell;
        let c = (b.bmin + b.bmax) * 0.5;
        let world = translation(Float3::new(cx - c.x, -b.bmin.y, cz - c.z));
        for piece in &b.pieces {
            let mi = MeshInstance { model: piece.path.clone(), ..Default::default() };
            scene.add(layer, world, Payload::MeshInstance(mi), SourceRef { doc, item: i as u64 + 1 });
        }

        res.centres.push(Float3::new(cx, 0.0, cz));
        res.bounds_min = Float3::new(res.bounds_min.x.min(cx - cell * 0.5), 0.0, res.bounds_min.z.min(cz - cell * 0.5));
        res.bounds_max = Float3::new(
            res.bounds_max.x.max(cx + cell * 0.5),
            res.bounds_max.y.max(b.bmax.y - b.bmin.y),
            res.bounds_max.z.max(cz + cell * 0.5),
        );
    }

    res.buildings = picked.len();
    res
}

#[cfg(test)]
mod tests {
    use super::sample_building_3k;

    #[test]
    fn three_kingdoms_sample_uses_freestanding_buildings() {
        for name in ["3k_prop_global_market_tent_04", "3k_citygate_gatewater2", "3k_citywall_towerfreestanding"] {
            assert!(sample_building_3k(name), "{name}");
        }
        for name in ["3k_blk_platform_stairs_01", "3k_set01_roof01side07m", "land_ship_small_display_2", "skybox_mtn_piece_01"] {
            assert!(!sample_building_3k(name), "{name}");
        }
    }
}
