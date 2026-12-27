//! What the editor takes of rpfm_lib's rigid models (`rigid_model_v2`).

/// Whether the editor draws a rigid model of this version: 6, and 5 (some grass, `water_plane`, `boulder_a`, read by rpfm_lib into the
/// same structures and written back as they were). rpfm_lib also reads 1 and 3 (Attila's skybox `test_box`, the Greek agora buildings)
/// and the later games' 7 and 8 (Three Kingdoms' models) into those structures too; Attila's 1 and 3 have no mesh the
/// renderer draws (docs/re/renderer.md, "StandardV4 / BurningFrameV3 / RainV3"). The model cache and the weather tool's sample map both
/// ask this.
pub fn drawn_version(version: u32) -> bool {
    matches!(version, 5..=8)
}

/// Whether a rigid model of this version is one the game draws nothing of: 1 and 3 (Attila's skybox `test_box`; the Greek agora
/// buildings' `greek_agora_*` and the statues, the same files in Rome 2's `models2_rome2.pack`: blocks of the StandardV4 / BurningFrameV3 /
/// RainV3 kinds, the same geometry four times, no textures; docs/re/renderer.md). Placing one is not an error: nothing is drawn, as a blank
/// placeholder's (the model cache's `rmv2: version 3 (expected 5 to 8)` for `greek_agora_main_hall_big_piece01_destruct01`).
pub fn placeholder_version(version: u32) -> bool {
    matches!(version, 1 | 3)
}

/// The skeleton a model names in its header, after its version and LOD count (versions 6 to 8), in lower case; `None` for a static model or another file.
pub fn skeleton_name(bytes: &[u8]) -> Option<String> {
    let version = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    if !bytes.starts_with(b"RMV2") || !(6..=8).contains(&version) {
        return None;
    }

    let name = bytes.get(12..140)?.split(|&b| b == 0).next()?;
    (!name.is_empty()).then(|| String::from_utf8_lossy(name).to_lowercase())
}

/// Reads a rigid model with rpfm_lib. rpfm_lib reads every material type Attila's engine loads (checked against its
/// `RIGID_MODEL_LOADER_V2::load_mesh`), `NonRenderable` (26) blocks included: they have indices but no vertices, and readers of a
/// model's geometry skip them.
pub fn decode(bytes: &[u8]) -> Result<rpfm_lib::files::rigidmodel::RigidModel, String> {
    use rpfm_lib::files::rigidmodel::RigidModel;
    use rpfm_lib::files::{Decodeable, DecodeableExtraData};

    RigidModel::decode(&mut std::io::Cursor::new(bytes), &Some(DecodeableExtraData::default())).map_err(|e| e.to_string())
}
