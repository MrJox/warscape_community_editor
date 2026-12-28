//! The Terrain tool (docs/plans/terrain_editor.md): Terry's replacement. Phase 2: a battle map opened as a document and shown whole.

mod armies;
mod armies_ui;
mod big_tiles;
mod borders;
mod cell_marks;
mod cell_paint;
mod explicit_tiles;
mod export;
mod factions;
mod factions_ui;
mod founding;
mod kin;
mod launch;
mod layout_view;
mod lighting;
mod lines;
mod map_panel;
mod outline;
mod picked;
mod picker;
mod placements;
mod prop_models;
mod provinces;
mod refill;
mod rows;
mod settlements;
mod settlements_ui;
mod skybox;
mod squares;
mod start_figures;
mod terry_view;
mod tool;
mod towns;
mod trees;
mod validate;

pub use tool::TerrainTool;
