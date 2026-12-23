//! The editor's own file formats: the ones it edits in place without re-serialising them (XML), and the ones rpfm_lib doesn't cover.

pub mod anim;
pub mod anim_events;
pub mod anim_meta;
pub mod anim_tables;
pub mod bmd3k;
pub mod building_lines;
pub mod building_logic;
pub mod bytes;
pub mod c_num;
pub mod cas2;
pub mod chmf;
pub mod compressed_map;
pub mod dds_decode;
pub mod dxt_encode;
pub mod env_value;
pub mod image_containers;
pub mod lf_region_png;
pub mod markers;
pub mod models_naval;
pub mod old_lists;
pub mod pixel_font;
pub mod png_file;
pub mod portrait_settings;
pub mod rigid_model;
pub mod text_encoding;
pub mod texture_convert;
pub mod three_kingdoms_tile_database;
pub mod tile_climate;
pub mod tile_entry;
pub mod tile_index;
pub mod variant_mesh;
pub mod wsmodel;
pub mod xml_doc;

pub use self::text_encoding::{TextEncoding, decode_text, encode_text};
pub use self::xml_doc::{XmlAttr, XmlDoc, XmlElement, XmlError, XmlSplice};
