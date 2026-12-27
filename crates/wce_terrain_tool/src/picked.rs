//! What is picked of a map's scene, entities and trees together, and what is done to all of it.

use wce_editor::editor::Editor;
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain::forest::TreeId;
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::item_tree;

/// The trees picked in a document.
fn selected_trees(e: &Editor, doc: DocumentId) -> Vec<TreeId> {
    e.selection.items().iter().filter(|s| s.doc == doc).filter_map(|s| item_tree(s.item)).collect()
}

/// The scene's entities picked in a document, its trees left out.
fn selected_entities(e: &Editor, doc: DocumentId) -> Vec<u64> {
    e.selection.items().iter().filter(|s| s.doc == doc && item_tree(s.item).is_none()).map(|s| s.item).collect()
}

pub fn select(e: &mut Editor, doc: DocumentId, items: &[u64]) {
    e.selection.clear();
    for &item in items {
        e.selection.add(SourceRef { doc, item });
    }
}

/// Deletes what is picked, entities or trees.
///
/// # Errors
///
/// They can't be deleted.
pub fn delete_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let (trees, ids) = (selected_trees(e, doc), selected_entities(e, doc));
    let mut n = 0;
    if !trees.is_empty() {
        n += e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?.delete_trees(&trees)?;
    }
    if !ids.is_empty() {
        crate::terry_view::delete(e, doc, &ids)?;
        n += ids.len();
    }
    e.selection.clear();
    Ok(format!("{n} deleted"))
}

/// Copies what is picked, a cell to the east, and picks the copies.
///
/// # Errors
///
/// They can't be copied.
pub fn duplicate_selected(e: &mut Editor, doc: DocumentId) -> Result<String, String> {
    let items: Vec<u64> = e.selection.items().iter().filter(|s| s.doc == doc).map(|s| s.item).collect();
    let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
    let copies = d.copy_items(&items, d.terry_frame.cell)?;
    select(e, doc, &copies);
    Ok(format!("{} copied", copies.len()))
}
