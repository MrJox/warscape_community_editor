//! The Unit tool (docs/plans/unit_editor.md): a variant mesh definition (VMD) as the document, worn by a unit of the DB in the renderer.

pub mod db;
mod document;
mod library;
mod problems;
pub mod slot_kinds;
mod speaker;
mod tool;
pub mod wardrobe;

const VIEWER_ONLY: &str = "The Three Kingdoms Unit tool is read-only.";

fn viewer_only(game: &str) -> bool {
    game == "three_kingdoms"
}

fn require_editable(game: &str) -> Result<(), String> {
    if viewer_only(game) { Err(VIEWER_ONLY.to_owned()) } else { Ok(()) }
}

pub use document::VmdDocument;
pub use tool::{UNIT_TOOL_ID, UnitTool};
