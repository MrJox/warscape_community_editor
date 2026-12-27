//! `.terry` edits of a map document: an attribute set (the Inspector, the gizmo: merged while one gesture lasts) and a structural edit
//! (entities added or removed: the text splices that did it). Both find their elements by entity id when they run, so they stay right
//! whatever the other edits did to the element table. Every one moves the document's `.terry` revision (the views draw the entities again).

use std::any::Any;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use wce_editor_core::command::Command;
use wce_formats::xml_doc::XmlSplice;
use wce_terrain::MapModel;

/// Moves with every `.terry` edit, undo and redo included, and knows which entities the last ones only moved: a scene of thousands is not
/// read again for each frame of a drag.
#[derive(Default)]
pub struct Revision {
    /// Which it is, and of the last ones what each did: the entity it moved, or none (anything else).
    log: Mutex<(u64, VecDeque<Option<u64>>)>,
}

pub type TerryRevision = Arc<Revision>;

/// How many revisions are remembered.
const REMEMBERED: usize = 65_536;

impl Revision {
    pub fn now(&self) -> u64 {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn next(&self, moved: Option<u64>) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        log.0 += 1;
        log.1.push_back(moved);
        if log.1.len() > REMEMBERED {
            log.1.pop_front();
        }
    }

    /// The entities moved, turned or scaled since a revision, when nothing else was done.
    pub fn moved_since(&self, revision: u64) -> Option<HashSet<u64>> {
        let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        let n = usize::try_from(log.0.checked_sub(revision)?).ok()?;
        let from = log.1.len().checked_sub(n)?;
        log.1.range(from..).copied().collect()
    }
}

/// An attribute of an entity's component (`component` empty: of the `<entity>` element itself, its name).
pub struct TerryAttrCommand {
    pub id: u64,
    pub component: String,
    pub attr: String,
    pub before: String,
    pub after: String,

    /// Commands of one gesture merge (0: never).
    pub key: u64,
    pub revision: TerryRevision,
}

impl TerryAttrCommand {
    fn put(&self, model: &mut Option<MapModel>, value: &str) {
        let Some(item) = model.as_mut().and_then(|m| m.project.as_mut()) else { return };
        let p = item.edit();
        if self.component.is_empty() {
            if let Some(e) = p.entity(self.id).map(|e| e.elem) {
                p.doc.set(e, &self.attr, value);
                p.reindex();
            }
        } else {
            p.set_attr(self.id, &self.component, &self.attr, value);
        }

        self.revision.next((self.component == "ECTransform").then_some(self.id));
    }
}

impl Command<Option<MapModel>> for TerryAttrCommand {
    fn name(&self) -> String {
        format!("{} {}", if self.component.is_empty() { "entity" } else { &self.component }, self.attr)
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.after.clone());
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        self.put(model, &self.before.clone());
    }

    fn merge_key(&self) -> u64 {
        self.key
    }

    fn merge_from(&mut self, next: &dyn Command<Option<MapModel>>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        if n.id != self.id || n.component != self.component || n.attr != self.attr {
            return false;
        }

        self.after.clone_from(&n.after);
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One attribute set on several entities (the Inspector on a multi-selection): one step on the history; the steps of one gesture merge.
pub struct TerryAttrsCommand {
    pub edits: Vec<TerryAttrCommand>,
    pub key: u64,
}

impl Command<Option<MapModel>> for TerryAttrsCommand {
    fn name(&self) -> String {
        format!("{} on {} entities", self.edits.first().map_or_else(String::new, |e| e.name()), self.edits.len())
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        for e in &mut self.edits {
            e.apply(model);
        }
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        for e in self.edits.iter_mut().rev() {
            e.revert(model);
        }
    }

    fn merge_key(&self) -> u64 {
        self.key
    }

    fn merge_from(&mut self, next: &dyn Command<Option<MapModel>>) -> bool {
        let Some(n) = next.as_any().downcast_ref::<Self>() else { return false };
        if n.edits.len() != self.edits.len()
            || n.edits.iter().zip(&self.edits).any(|(a, b)| a.id != b.id || a.component != b.component || a.attr != b.attr)
        {
            return false;
        }

        for (a, b) in self.edits.iter_mut().zip(&n.edits) {
            a.after.clone_from(&b.after);
        }

        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Entities added or removed: the splices that did it (made with `TerryProject::insert_entities` / `remove_entities`, already in the
/// document when pushed: applying them again is skipped the first time).
pub struct TerrySpliceCommand {
    pub name: String,
    pub splices: Vec<XmlSplice>,
    pub done: bool,
    pub revision: TerryRevision,
}

impl Command<Option<MapModel>> for TerrySpliceCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, model: &mut Option<MapModel>) {
        if self.done {
            self.done = false;
            self.revision.next(None);
            return;
        }

        if let Some(item) = model.as_mut().and_then(|m| m.project.as_mut()) {
            item.edit().redo(&self.splices);
            self.revision.next(None);
        }
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        if let Some(item) = model.as_mut().and_then(|m| m.project.as_mut()) {
            item.edit().undo(&self.splices);
            self.revision.next(None);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revision_knows_what_only_moved() {
        let r = Revision::default();
        assert_eq!(r.moved_since(0), Some(HashSet::new()));
        r.next(None);
        let made = r.now();
        r.next(Some(7));
        r.next(Some(9));
        r.next(Some(7));
        assert_eq!(r.moved_since(made), Some(HashSet::from([7, 9])));
        assert_eq!(r.moved_since(made - 1), None);
        assert_eq!(r.moved_since(r.now() + 1), None);
        for _ in 0..REMEMBERED {
            r.next(Some(1));
        }
        assert_eq!(r.moved_since(made), None);
    }
}
