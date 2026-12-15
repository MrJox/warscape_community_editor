//! The UI tool of the Warscape Community Editor: Total War UI layouts as documents.

mod commands;
mod document;
mod files_panel;
pub mod settings;
mod tool;

pub use document::{Source, UiDocument};
pub use tool::UiTool;
