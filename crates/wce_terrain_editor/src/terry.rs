//! `.terry` edits of a map document: an attribute set (the Inspector, the gizmo: merged while one gesture lasts) and a structural edit
//! (entities added or removed: the text splices that did it). Both find their elements by entity id when they run, so they stay right
//! whatever the other edits did to the element table. Every one moves the document's `.terry` revision (the views draw the entities again).

use std::any::Any;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use wce_editor_core::command::Command;
use wce_formats::xml_doc::XmlSplice;
use wce_terrain::MapModel;

/// Moves with every `.terry` edit, undo and redo included, and knows which entities each of the last ones touched: what is made from the
/// scene follows those alone, whatever the edit. There is no "something changed": an edit always says what.
#[derive(Default)]
pub struct Revision {
    /// Which it is, and what each of the last ones did.
    log: Mutex<(u64, VecDeque<Edit>)>,
}

pub type TerryRevision = Arc<Revision>;

#[derive(Clone)]
enum Edit {
    /// Moved, turned or scaled an entity.
    Moved(u64),

    /// Added, took away or changed entities.
    Changed(Arc<[u64]>),
}

/// What edits did to a scene's entities. One that is not in the scene (any more) was taken away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneChanges {
    /// Those only moved, turned or scaled.
    pub moved: HashSet<u64>,

    /// Those that came, went or are otherwise not what they were (none of them in `moved`).
    pub changed: HashSet<u64>,
}

impl SceneChanges {
    pub fn all(&self) -> impl Iterator<Item = u64> + '_ {
        self.moved.iter().chain(&self.changed).copied()
    }
}

/// How many revisions are remembered: far more than edits come between two frames.
const REMEMBERED: usize = 65_536;

impl Revision {
    pub fn now(&self) -> u64 {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn next(&self, edit: Edit) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        log.0 += 1;
        log.1.push_back(edit);
        if log.1.len() > REMEMBERED {
            log.1.pop_front();
        }
    }

    /// What was done since a revision; none: it is not remembered (read the scene again).
    pub fn since(&self, revision: u64) -> Option<SceneChanges> {
        let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        let n = usize::try_from(log.0.checked_sub(revision)?).ok()?;
        let from = log.1.len().checked_sub(n)?;
        let mut out = SceneChanges::default();
        for edit in log.1.range(from..) {
            match edit {
                Edit::Moved(id) => {
                    out.moved.insert(*id);
                }
                Edit::Changed(ids) => out.changed.extend(ids.iter().copied()),
            }
        }
        out.moved.retain(|id| !out.changed.contains(id));
        Some(out)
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
            p.set_entity_attr(self.id, &self.attr, value);
        } else {
            p.set_attr(self.id, &self.component, &self.attr, value);
        }

        let moved = self.component == "ECTransform";
        self.revision.next(if moved { Edit::Moved(self.id) } else { Edit::Changed(Arc::new([self.id])) });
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

    /// The entities they touch (`TerryProject::take_touched`).
    pub touched: Arc<[u64]>,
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
            self.revision.next(Edit::Changed(self.touched.clone()));
            return;
        }

        if let Some(item) = model.as_mut().and_then(|m| m.project.as_mut()) {
            item.edit().redo(&self.splices, &self.touched);
            self.revision.next(Edit::Changed(self.touched.clone()));
        }
    }

    fn revert(&mut self, model: &mut Option<MapModel>) {
        if let Some(item) = model.as_mut().and_then(|m| m.project.as_mut()) {
            item.edit().undo(&self.splices, &self.touched);
            self.revision.next(Edit::Changed(self.touched.clone()));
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
    fn a_revision_knows_what_was_done() {
        let r = Revision::default();
        assert_eq!(r.since(0), Some(SceneChanges::default()));
        r.next(Edit::Moved(7));
        let from = r.now();
        r.next(Edit::Moved(7));
        r.next(Edit::Moved(9));
        r.next(Edit::Changed(Arc::new([9, 12])));
        assert_eq!(r.since(from), Some(SceneChanges { moved: [7].into(), changed: [9, 12].into() }));
        assert_eq!(r.since(r.now()), Some(SceneChanges::default()));
        assert_eq!(r.since(r.now() + 1), None);
        for _ in 0..REMEMBERED {
            r.next(Edit::Moved(1));
        }
        assert_eq!(r.since(from), None, "too long ago");
    }
}
