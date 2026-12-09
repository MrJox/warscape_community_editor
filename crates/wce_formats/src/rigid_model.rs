//! What the editor takes of rpfm_lib's rigid models (`rigid_model_v2`).

/// Whether the editor draws a rigid model of this version: 6, and 5 (some grass, `water_plane`, `boulder_a`, read by rpfm_lib into the
/// same structures and written back as they were). rpfm_lib also reads 1 and 3 (Attila's skybox `test_box`, the Greek agora buildings)
/// and Warhammer's 7 and 8; Attila's 1 and 3 have no mesh the renderer draws (docs/re/renderer.md, "Uk54 / Uk56 / Uk57"), 7 and 8 were
/// never checked. The model cache and the weather tool's sample map both ask this.
pub fn drawn_version(version: u32) -> bool {
    matches!(version, 5 | 6)
}

/// Whether a rigid model of this version is one the game draws nothing of: 1 and 3 (Attila's skybox `test_box`; the Greek agora
/// buildings' `greek_agora_*` and the statues, the same files in Rome 2's `models2_rome2.pack`: blocks of the Uk54 / Uk56 / Uk57
/// kinds, the same geometry four times, no textures; docs/re/renderer.md). Placing one is not an error: nothing is drawn, as a blank
/// placeholder's (the model cache's `rmv2: version 3 (expected 5 or 6)` for `greek_agora_main_hall_big_piece01_destruct01`).
pub fn placeholder_version(version: u32) -> bool {
    matches!(version, 1 | 3)
}

/// Material types rpfm_lib names but cannot read: `WeightedSkinDecal` (80) and `WeightedSkinDecalDirtmap` (81) have the default
/// material layout of their non-skin twins (`WeightedDecal` 77, `WeightedDecalDirtmap` 78), and `NonRenderable` (26) a layout of its own
/// that nothing draws. A file with any of them failed whole: a TDD character's head, the Mordor orcs' full skins, three ships' flags,
/// Helm's Deep's gate (the materials survey, `wce_render`'s `unit_materials_survey` example, 2026-12-09).
const READ_AS: [(u16, u16); 2] = [(80, 77), (81, 78)];
const NON_RENDERABLE: u16 = 26;

/// Reads a rigid model as rpfm_lib does, and when rpfm_lib refuses one of the material types above: the skin decal blocks are read as
/// their twins and given their own type back, the non-renderable blocks are left out (their LOD has one mesh fewer).
pub fn decode(bytes: &[u8]) -> Result<rpfm_lib::files::rigidmodel::RigidModel, String> {
    use rpfm_lib::files::rigidmodel::RigidModel;
    use rpfm_lib::files::rigidmodel::materials::MaterialType;
    use rpfm_lib::files::{Decodeable, DecodeableExtraData};

    let read = |b: &[u8]| RigidModel::decode(&mut std::io::Cursor::new(b), &Some(DecodeableExtraData::default()));
    let first = match read(bytes) {
        Ok(m) => return Ok(m),
        Err(e) => e.to_string(),
    };
    let Some((patched, retyped)) = patch_blocks(bytes) else { return Err(first) };
    let mut model = read(&patched).map_err(|e| e.to_string())?;
    for (lod, mesh, ty) in retyped {
        let Some(block) = model.lods_mut().get_mut(lod).and_then(|l| l.mesh_blocks_mut().get_mut(mesh)) else { continue };
        if let Ok(t) = MaterialType::try_from(ty) {
            block.mesh_mut().set_material_type(t);
        }
    }

    Ok(model)
}

/// A version 5 or 6 file's blocks walked by their sizes: the skin decal types swapped for their twins, the non-renderable blocks cut
/// out. None when there is nothing to change or the file is not laid out as expected. The blocks changed: (lod, mesh, its own type).
fn patch_blocks(bytes: &[u8]) -> Option<(Vec<u8>, Vec<(usize, usize, u16)>)> {
    let u16_at = |o: usize| bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let version = u32_at(4)?;
    let skeleton = match version {
        6 => 128,
        5 => 512,
        _ => return None,
    };
    let lods = usize::from(u16_at(8)?);
    let lod_headers = 12 + skeleton;
    const LOD_HEADER: usize = 20;
    let mut out = bytes.get(..lod_headers + lods * LOD_HEADER)?.to_vec();
    let mut at = lod_headers + lods * LOD_HEADER;
    let (mut retyped, mut changed) = (vec![], false);
    for lod in 0..lods {
        let count = u32_at(lod_headers + lod * LOD_HEADER)? as usize;
        let mut kept = 0u32;
        for _ in 0..count {
            let ty = u16_at(at)?;
            let size = u32_at(at + 4)? as usize;
            let block = bytes.get(at..at + size).filter(|_| size >= 8)?;
            at += size;
            if ty == NON_RENDERABLE {
                changed = true;
                continue;
            }
            let start = out.len();
            out.extend_from_slice(block);
            if let Some(&(_, twin)) = READ_AS.iter().find(|(own, _)| *own == ty) {
                out[start..start + 2].copy_from_slice(&twin.to_le_bytes());
                retyped.push((lod, kept as usize, ty));
                changed = true;
            }
            kept += 1;
        }
        let h = lod_headers + lod * LOD_HEADER;
        out[h..h + 4].copy_from_slice(&kept.to_le_bytes());
    }
    out.extend_from_slice(bytes.get(at..)?);
    changed.then_some((out, retyped))
}
