//! The tile database's render parameters the terrain and water shaders read (`terrain/tiles/<kind>/tile_database.bin`, the winning
//! pack's; the engine loads them into tweakables in `set_render_params`), read once per kind.

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::tile_database::TileDatabase;

use super::Renderer;

/// The values of one kind's database (`battle`, `campaign`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TileParams {
    /// `ps30_blend`'s `g_normal_scales` (`WARSCAPE::setup_terrain_shader`): `normal_lf_scale`, `normal_tile_scale`,
    /// `normal_terrain_scale`.
    pub normal_scales: [f32; 3],

    /// The campaign sea's and lakes' `g_transparency_exponential_scale` and the sea's surface repeats
    /// (`TERRAIN_SCENE_NODE::set_shader_constants`; its tweaks `campaign_sea_transparency_override` / `campaign_sea_uv_scale` are -1, off).
    pub campaign_sea_transparency: f32,
    pub campaign_lake_transparency: f32,
    pub campaign_sea_uv_scale: f32,
}

impl Default for TileParams {
    /// The engine's tweakers before a database sets them, and Attila's campaign sea values (both shipped databases have them).
    fn default() -> Self {
        Self { normal_scales: [1.0; 3], campaign_sea_transparency: 35.0, campaign_lake_transparency: 30.0, campaign_sea_uv_scale: 0.1 }
    }
}

impl Renderer {
    /// The database of `kind` (`battle`, `campaign`), its defaults when the packs have none (Rome 2's are XML) or it does not decode.
    pub(crate) fn tile_params(&mut self, kind: &'static str) -> TileParams {
        if let Some(p) = self.tile_params.get(kind) {
            return *p;
        }

        let path = format!("terrain/tiles/{kind}/tile_database.bin");
        let decoded = self.files.read(&path).ok().and_then(|bytes| TileDatabase::decode(&mut Cursor::new(bytes), &None).ok());
        let p = decoded.map_or_else(TileParams::default, |db| {
            let r = db.render_params();
            let or = |v: f32, d: f32| if v > 0.0 { v } else { d };
            let d = TileParams::default();
            TileParams {
                normal_scales: [*r.normal_lf_scale(), *r.normal_tile_scale(), *r.normal_terrain_scale()],
                campaign_sea_transparency: or(*r.campaign_sea_transparency_scale(), d.campaign_sea_transparency),
                campaign_lake_transparency: or(*r.campaign_lake_transparency_scale(), d.campaign_lake_transparency),
                campaign_sea_uv_scale: or(*r.campaign_sea_uv_scale(), d.campaign_sea_uv_scale),
            }
        });
        self.tile_params.insert(kind, p);
        p
    }
}
