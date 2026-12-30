//! What is picked of a map's scene, and what is done to all of it.

use wce_editor::editor::Editor;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain_editor::MapDocument;

fn selected(e: &Editor, doc: DocumentId) -> Vec<u64> {
    e.selection.items().iter().filter(|s| s.doc == doc).map(|s| s.item).collect()
}

pub fn select(e: &mut Editor, doc: DocumentId, items: &[u64]) {
    e.selection.clear();
    for &item in items {
        e.selection.add(SourceRef { doc, item });
    }
}

/// Deletes what is picked.
///
/// # Errors
///
/// They can't be deleted.
pub fn delete_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let ids = selected(e, doc);
    if !ids.is_empty() {
        crate::terry_view::delete(e, doc, &ids)?;
    }
    e.selection.clear();
    Ok(format!("{} deleted", ids.len()))
}

/// Copies what is picked, a cell to the east, and picks the copies.
///
/// # Errors
///
/// They can't be copied.
pub fn duplicate_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let items = selected(e, doc);
    let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
    let copies = d.copy_entities(&items, d.terry_frame.cell)?;
    select(e, doc, &copies);
    Ok(format!("{} copied", copies.len()))
}
