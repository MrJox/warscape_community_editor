//! The Terrain tool's document: a battle map open in the editor (docs/plans/terrain_editor.md, Phase 2).

pub mod areas;
pub mod cells;
pub mod document;
pub mod forest;
pub mod hexes;
pub mod lf;
pub mod lf_region;
mod save_validation;
pub mod start;
pub mod terry;
pub mod trees_image;

pub use document::{MapDocument, MapSource};

#[cfg(test)]
mod publication_tests;
