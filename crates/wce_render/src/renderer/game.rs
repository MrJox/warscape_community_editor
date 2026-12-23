//! What a game's renderer does differently from Attila's: the shaders of its passes and how it feeds them (docs/re/rome2_renderer.md).

use wce_vfs::files::Files;

/// The renderer of a game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderGame {
    /// Attila's, and every game after it (Thrones of Britannia...), and a folder of extracted files, which says no game.
    #[default]
    Attila,

    /// Rome 2's: the luminance statistics in log Y (CIE log Y xy), the single tones biases, its own terrain and ocean shaders.
    Rome2,

    /// Three Kingdoms': its shaders are named otherwise ([`three_kingdoms_shader_names`]); docs/re/three_kingdoms_renderer.md has the
    /// passes that differ from Attila's.
    ThreeKingdoms,
}

impl RenderGame {
    /// The renderer of the game the files are of.
    pub fn of(files: &dyn Files) -> Self {
        match files.game().map(|g| g.key) {
            Some("rome_2") => Self::Rome2,
            Some("three_kingdoms") => Self::ThreeKingdoms,
            _ => Self::Attila,
        }
    }

    /// Whether the game has the fire variant of a material's G-buffer shaders. Rome 2's packs have rigidstandardfire only (no
    /// rigidtileddirtmapfiremesh, rigidwithdirtburnmesh or rigidambientmapfiremesh): its burning dirt, tiled dirt and ambient map meshes
    /// keep their plain shaders.
    pub(crate) fn has_fire_shaders(self, kind: crate::model_cache::MeshKind) -> bool {
        self != Self::Rome2 || kind == crate::model_cache::MeshKind::Standard
    }

    /// Whether the game has the global snow normals (`SNOW_NORMALS`, `s_snow_normals`). Rome 2's packs have no
    /// `commontextures/snow_normal.dds` and none of its pixel shaders binds a snow texture (its snow is a mask, `g_snow_mask`): nothing
    /// asks for it there. Attila and the games after it have them (Thrones of Britannia's data.pack).
    pub(crate) fn has_snow_normals(self) -> bool {
        self != Self::Rome2
    }

    /// Whether the game has the campaign tree clumps' shaders (`rigidcampaignvegetation`, `MeshKind::CampaignVegetation`). Rome 2's
    /// packs have none (its campaign trees are `rigidcampaigntrees`, another vertex input, not drawn here): nothing asks for them there.
    /// Attila and the games after it have them (Thrones of Britannia's packs, the MSAA and z-prefill variants too).
    pub(crate) fn has_campaign_vegetation(self) -> bool {
        self != Self::Rome2
    }

    /// Whether the game scales its shadow cascades to a depth buffer analysis (`shadow_map_depth_buffer_analysis`, `analyse_depth`).
    /// Rome 2's packs have no such shaders and its cascades take no analysis (docs/re/rome2_renderer.md: the splits from the camera's
    /// near plus the row of lengths): nothing asks for them there.
    pub(crate) fn has_depth_analysis(self) -> bool {
        self != Self::Rome2
    }

    /// Whether the game's packs have the shader of a `super::POST_SHADERS` pass. Three Kingdoms' have none: its tone mapping and fog
    /// have shaders of their own (post_3k.rs, `pass_fog_3k`) and its ambient occlusion is not drawn.
    pub(crate) fn has_post_shaders(self) -> bool {
        self != Self::ThreeKingdoms
    }

    /// Whether the game has the G-buffer shader of the meshes blended into the terrain (`MeshKind::TerrainBlend`). Three Kingdoms has
    /// none: its models with the material (small rocks) name a shader of their own (`xml_material`).
    pub(crate) fn has_terrain_blend(self) -> bool {
        self != Self::ThreeKingdoms
    }
}

/// The Three Kingdoms fxc names that may hold the shader Attila names `name`, the likeliest first. Attila's
/// `dx11_[<defines>]sm_3_0_<family>.hlsl_<stage>_[<stage>30_]<entry>` is 3K's
/// `dx11_<family>.hlsl_[enable_shadows_]sm_5_0__<stage>_[<stage>40_]<entry>`; the shadows variant comes first when Attila's name has
/// shadows (or no defines), as the game draws with shadows on. The common shaders are the standard materials' (`rigidcommon` ->
/// `rigidstandard`, `weightedcommon` -> `weighted`), the common shadow pixel shaders `fx__rigidcommon`'s and `fx__weighted`'s, and a
/// few entries are renamed. Empty for a name of another form. No file has the names of the passes 3K builds otherwise (terrain, tone
/// mapping, SSAO, particles, OIT).
pub fn three_kingdoms_shader_names(name: &str) -> Vec<String> {
    let Some((left, right)) = name.strip_prefix("dx11_").and_then(|n| n.split_once(".hlsl_")) else { return vec![] };

    // `<defines>sm_<a>_<b>_<family>`: the defines are what comes before the last shader model
    let sm_at = (0..left.len().saturating_sub(6)).rev().find(|&i| {
        let b = &left.as_bytes()[i..i + 7];
        b.starts_with(b"sm_") && b[3].is_ascii_digit() && b[4] == b'_' && b[5].is_ascii_digit() && b[6] == b'_'
    });
    let (defines, family) = match sm_at {
        Some(i) => (&left[..i], &left[i + 7..]),
        None => ("", left),
    };
    let family = family.strip_prefix("default_").unwrap_or(family);

    // `<stage>_[<stage><version>_]<entry>`, as `ps_ps30_main`, `ps_ps_blur_x` or `ps_pixel_resolve`
    let Some((stage, rest)) = right.split_once('_') else { return vec![] };
    if stage.len() != 2 {
        return vec![];
    }

    let after_stage = rest.strip_prefix(stage);
    let (version, entry) = match after_stage {
        Some(r) if r.len() > 3 && r.as_bytes()[..2].iter().all(u8::is_ascii_digit) && r.as_bytes()[2] == b'_' => (Some(&r[..2]), &r[3..]),
        Some(r) if r.starts_with('_') => (None, &r[1..]),
        _ => (None, rest),
    };

    let family = match (family, stage) {
        // The trees' shadow shaders are their own families' (`vs40_shadow`, `ps40_shadow`; the leaves' alpha-tested): 3K's
        // `*common_v3` only has the main vertex shader and the selection pixel shaders.
        ("rigidleafcommon_v3", _) if entry.starts_with("shadow") => "rigidleaf_v3",
        ("rigidbranchcommon_v3", _) if entry.starts_with("shadow") => "rigidbranch_v3",
        // The alpha-tested casters' is with the standard material's; the plain one, of no texture, with the effects'.
        ("rigidcommon", "ps") if entry.starts_with("shadow") && entry != "shadow_alpha_test" => "fx__rigidcommon",
        // The skinned casters', alpha-tested (skinned.rs asks for the opaque ones' by its 3K name).
        ("weightedcommon", "ps") if entry.starts_with("shadow") => "fx__weighted",
        ("rigidcommon", _) => "rigidstandard",
        ("weightedcommon", _) => "weighted",
        (f, _) => f,
    };

    let renamed = match entry {
        "skinlm_highdef" => "skinlm",
        "slm_highdef" => "slm",
        "main_high" => "main_sm40",
        "diffuse" | "diffuse_bugged" => "diffuse_main_standard",
        "parallax" | "parallax_bugged" => "parallax_main_standard",
        "alpha_blend_40" => "alpha_blend",
        e => e.strip_suffix("_wide").or_else(|| e.strip_suffix("_ms")).unwrap_or(e),
    };

    let shadows: &[&str] = if defines.is_empty() || defines.contains("shadows") { &["enable_shadows_", ""] } else { &[""] };
    let mut profiles = vec![];
    if stage == "cs" {
        profiles.push("cs50".to_owned());
    }

    if let Some(v) = version {
        profiles.push(if matches!(stage, "vs" | "ps" | "gs") { format!("{stage}40") } else { format!("{stage}{v}") });
    }

    profiles.push(stage.to_owned());
    let mut out = vec![];
    for e in [entry, renamed] {
        for shadows in shadows {
            for p in &profiles {
                let n = format!("dx11_{family}.hlsl_{shadows}sm_5_0__{stage}_{p}_{e}");
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::three_kingdoms_shader_names;

    #[test]
    fn three_kingdoms_names() {
        let first = |n: &str| three_kingdoms_shader_names(n).into_iter().next();
        assert_eq!(
            first("dx11_sm_3_0_skydome.hlsl_vs_vs30_main").as_deref(),
            Some("dx11_skydome.hlsl_enable_shadows_sm_5_0__vs_vs40_main")
        );
        let all = three_kingdoms_shader_names("dx11_sm_4_0_rigidcommon.hlsl_vs_vs30_main");
        assert!(all.contains(&"dx11_rigidstandard.hlsl_sm_5_0__vs_vs40_main".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_pointlightsmoothfalloff.hlsl_ps_ps30_slm_highdef");
        assert!(all.contains(&"dx11_pointlightsmoothfalloff.hlsl_sm_5_0__ps_ps40_slm".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_rigidcommon.hlsl_ps_ps30_shadow_alpha_test");
        assert!(all.contains(&"dx11_rigidstandard.hlsl_sm_5_0__ps_ps40_shadow_alpha_test".to_owned()));
        // a shader without the alpha test would cast the shadow of the whole card
        assert!(all.iter().all(|n| n.ends_with("_shadow_alpha_test")), "{all:?}");
        let all = three_kingdoms_shader_names("dx11_sm_3_0_rigidcommon.hlsl_ps_ps30_shadow");
        assert!(all.contains(&"dx11_fx__rigidcommon.hlsl_sm_5_0__ps_ps40_shadow".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_weightedcommon.hlsl_ps_ps30_shadow");
        assert!(all.contains(&"dx11_fx__weighted.hlsl_sm_5_0__ps_ps40_shadow".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_weightedcommon.hlsl_vs_vs30_shadow_4_bones");
        assert!(all.contains(&"dx11_weighted.hlsl_sm_5_0__vs_vs40_shadow_4_bones".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_hdr_tone_mapper.hlsl_ps_ps_blur_x");
        assert!(all.contains(&"dx11_hdr_tone_mapper.hlsl_sm_5_0__ps_ps_blur_x".to_owned()));
        let all =
            three_kingdoms_shader_names("dx11_enable_shadows_shadows_hardware_gather_5_0_sm_5_0_rigidstandard.hlsl_ps_ps30_alpha_blend_40");
        assert!(all.contains(&"dx11_rigidstandard.hlsl_enable_shadows_sm_5_0__ps_ps40_alpha_blend".to_owned()));
        let all = three_kingdoms_shader_names("dx11_sm_3_0_rigidgrass.hlsl_ps_ps30_shadow_grass");
        assert!(all.iter().all(|n| n.starts_with("dx11_rigidgrass.")));
        let first = |n: &str| three_kingdoms_shader_names(n).into_iter().find(|n| !n.contains("enable_shadows"));
        assert_eq!(
            first("dx11_sm_3_0_rigidleafcommon_v3.hlsl_vs_vs30_shadow").as_deref(),
            Some("dx11_rigidleaf_v3.hlsl_sm_5_0__vs_vs40_shadow")
        );
        assert_eq!(
            first("dx11_sm_3_0_rigidbranchcommon_v3.hlsl_ps_ps30_shadow").as_deref(),
            Some("dx11_rigidbranch_v3.hlsl_sm_5_0__ps_ps40_shadow")
        );
        assert!(three_kingdoms_shader_names("editor_grid").is_empty());
    }
}
