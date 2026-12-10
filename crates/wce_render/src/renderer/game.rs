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
}

impl RenderGame {
    /// The renderer of the game the files are of.
    pub fn of(files: &dyn Files) -> Self {
        match files.game().map(|g| g.key) {
            Some("rome_2") => Self::Rome2,
            _ => Self::Attila,
        }
    }

    /// Whether the game has the fire variant of a material's G-buffer shaders. Rome 2's packs have rigidstandardfire only (no
    /// rigidtileddirtmapfiremesh, rigidwithdirtburnmesh or rigidambientmapfiremesh): its burning dirt, tiled dirt and ambient map meshes
    /// keep their plain shaders.
    pub(crate) fn has_fire_shaders(self, kind: crate::model_cache::MeshKind) -> bool {
        self == Self::Attila || kind == crate::model_cache::MeshKind::Standard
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
}
