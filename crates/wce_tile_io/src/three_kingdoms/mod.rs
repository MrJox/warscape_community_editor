//! Total War: THREE KINGDOMS: what its tiles do differently from Attila's (docs/formats/three_kingdoms_tile_database.md).

pub mod carried_objects;
pub mod dxt5;
pub mod mesh_file;
pub mod nogo;
pub mod objects;
pub mod prefabs;
pub mod river;
pub mod terrain;
pub mod terrain_edit;

pub use wce_formats::three_kingdoms_tile_database as tile_database;
