//! Asset import: an artist's files (`.tga`, `.cs2`) and game-ready ones to the files the game reads, without BOB. No UI and no GPU: the
//! editor, a command line and the tests use it alike. The design: `docs/plans/asset_import.md`.
//!
//! An import goes in steps, so that a dialog can stand between any two of them:
//!
//! 1. [`look()`]: files and folders become [`Asset`]s, each with its kind, its companion files, the settings it would be imported with
//!    ([`settings`] has the order they are taken in) and what is wrong so far.
//! 2. [`import::prepare`]: converts and checks one asset. Nothing is written.
//! 3. [`Prepared::publish`]: writes the asset's sources, game files and settings file, all of them or none.
//!
//! [`reimport()`] and [`delete`] work from the settings file (`<asset>.wce_import`) an import leaves beside its source: it lists what was
//! made, with hashes, so that a file edited by hand is never overwritten or deleted unasked. [`rebuild`] makes the game files again from
//! sources and settings that came from a teammate. [`undo`] takes back what was just imported.
//! [`textures()`] looks at what an imported building or unit part still needs, where its file says it is. [`pack`] puts all that the
//! project has for the game into a mod pack.

pub mod bone_table;
pub mod building;
pub mod clip;
pub mod events;
pub mod geometry;
mod hash;
pub mod import;
pub mod look;
pub mod material;
pub mod model;
mod motion;
pub mod names;
pub mod pack;
pub mod part;
pub mod problem;
mod publish;
pub mod ready;
pub mod reimport;
pub mod rig;
pub mod rules;
pub mod scene;
pub mod settings;
pub mod skeleton;
pub mod texture;
mod vertex_order;
pub mod wanted;
pub mod words;

pub use building::BuildingSettings;
pub use clip::ClipSettings;
pub use hash::hash;
pub use import::{Outcome, Owners, Prepared, import, import_one, undo};
pub use look::{Asset, Batch, Choices, Refused, Source, look};
pub use part::PartSettings;
pub use problem::{Answer, Level, Problem};
pub use reimport::{State, delete, delete_leftovers, find, leftovers, list, rebuild, reimport, state};
pub use settings::{ImportFile, Kind, Machine, Project, Purpose, TextureSettings};
pub use wanted::{Wanted, textures};

/// The pack of the game or of a mod that has a file, by the path the game reads it at (loose files don't count): importing over it
/// replaces it.
pub type GamePacks<'a> = &'a dyn Fn(&str) -> Option<String>;
