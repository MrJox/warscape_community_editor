//! The renderer: the game's own shaders on D3D11, fed from the scene and the environment.

pub mod anim_pose;
pub mod animated_prop;
pub mod campaign_character;
pub mod cbuffers;
pub mod cloth_sim;
pub mod draw_set;
pub mod environment_apply;
pub mod files;
pub mod gpu_adapter;
pub mod gpu_timer;
pub mod image_io;
mod leaf_cut;
pub mod model_cache;
pub mod particles;
pub mod render_target;
pub mod renderer;
pub mod sea_surface;
pub mod shader_lib;
pub mod ship_flags;
pub mod ship_model;
pub mod skinned_geometry;
pub mod sky_prefab;
pub mod texture;
pub mod unit_animation;
pub mod unit_animation_check;
pub mod unit_assembly;
pub mod unit_catalog;
pub mod unit_gore;
pub mod vfx_rome2;
pub mod wind;

/// An error of the renderer: what failed, in words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RenderError(pub String);

impl From<windows_core::Error> for RenderError {
    fn from(error: windows_core::Error) -> Self {
        Self(error.to_string())
    }
}
