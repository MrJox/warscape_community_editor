//! The weather tool's pieces that need no window: the sample map and its document, and the weather files (.environment, .lighting,
//! weather_definitions.xml, vfx/*.xml) as documents, and what the game asks the weather selection database for.

pub mod definitions;
mod environment_file_sections;
pub mod environment_sections;
pub mod sample_map;
pub mod sample_map_document;
pub mod variation_rules;
pub mod xml_file_document;
