//! The Unit tool (docs/plans/unit_editor.md): a variant mesh definition (VMD) as the document, worn by a unit of the DB in the renderer.

pub mod db;
mod document;
mod library;
mod problems;
pub mod slot_kinds;
mod speaker;
mod tool;
pub mod wardrobe;

pub use document::VmdDocument;
pub use tool::{UNIT_TOOL_ID, UnitTool};
