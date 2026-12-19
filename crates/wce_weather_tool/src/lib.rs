//! The Weather / Lighting tool: battle .environment and campaign .lighting as documents, weather_definitions.xml in its own panel (vfx
//! files are the VFX tool's), a live preview of the active environment (cross-fadable with a second one) on the sample map, the weather selection database
//! (the Weather files panel's battle conditions, the Weather database window). Port of the weather_editor application onto the shared shell; everything it did is a command here too
//! (docs/tools/weather.md).

pub mod commands;
pub mod definitions_panel;
mod gallery;
mod mix;
pub mod picker;
mod preview;
mod reference;
mod sky_strip;
pub mod tool;
pub mod variation_editor;
mod visual;

pub use tool::WeatherTool;
