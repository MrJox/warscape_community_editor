//! The Terrain tool's model (docs/plans/terrain_editor.md): a map as data, independent of any game's files. wce_terrain_io reads the
//! game's files into it and writes them out of it.

pub mod bca;
pub mod campaign_characters;
pub mod campaign_factions;
pub mod campaign_families;
pub mod campaign_founding;
pub mod campaign_lords;
pub mod campaign_props;
pub mod campaign_provinces;
pub mod campaign_settlements;
pub mod campaign_start;
pub mod cell_edit;
pub mod cells;
pub mod deployment;
pub mod explicit;
pub mod forest;
pub mod hex_grid;
pub mod lf_edit;
pub mod lf_patch;
pub mod lf_region;
pub mod locations;
pub mod map;
pub mod map_hex;
pub mod nogo;
pub mod paged;
pub mod pyramid;
pub mod table_xml;
pub mod terry;
pub mod trees_image;

pub use map::{Item, LayerRole, LfRole, MapKind, MapModel};
