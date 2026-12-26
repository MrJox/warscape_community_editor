//! A weather file as a document: .environment (battle), .lighting (campaign, porthole), weather_definitions.xml, vfx/*.xml. The lossless XmlDoc
//! is the model; every edit is a command on the document's stack, so undo and redo, merged drags and the modified marker come from the shared
//! core. Saving writes the original bytes with only the edited spans changed (`XmlDoc::save`), as a loose file in the project's loose folder
//! (`<projects>/loose`, mounted before the packs) keeping the in-pack path.

use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

use wce_editor_core::autosave::AutosaveMeta;
use wce_editor_core::command::{Command, CommandStack, History};
use wce_editor_core::document::{Document, DocumentCore, SaveTarget};
use wce_editor_core::inspector::Inspector;
use wce_formats::env_value::{ValueKind, format_value, parse_value};
use wce_formats::xml_doc::{XmlDoc, decode_entities, encode_entities};
use wce_scene::environment::{EnvironmentParams, read_environment};
use wce_scene::render_scene::{LayerId, RenderScene, SourceRef};

/// Where a weather file came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// In-pack path, lower case; empty for a file opened from disk.
    pub vfs_path: String,

    /// File it was read from.
    pub disk: PathBuf,

    /// Pack name or "loose".
    pub label: String,
}

struct XmlAttrCommand {
    name: String,
    elem: usize,
    attr: usize,
    before: Vec<u8>,
    after: Vec<u8>,
    gesture: u64,
}

impl Command<XmlDoc> for XmlAttrCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, xml: &mut XmlDoc) {
        xml.set_attr_raw(self.elem, self.attr, self.after.clone());
    }

    fn revert(&mut self, xml: &mut XmlDoc) {
        xml.set_attr_raw(self.elem, self.attr, self.before.clone());
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) ^ ((self.attr as u64) << 48) } else { 0 }
    }

    fn merge_from(&mut self, next: &dyn Command<XmlDoc>) -> bool {
        match next.as_any().downcast_ref::<Self>() {
            Some(n) if n.elem == self.elem && n.attr == self.attr => {
                self.after = n.after.clone();
                true
            }

            _ => false,
        }
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![self.elem as u64]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Several attributes of one element set at once (a colour's channels, a range's min and max): one undo entry, merged over a drag.
struct XmlAttrsCommand {
    name: String,
    elem: usize,

    /// (attribute, before, after).
    attrs: Vec<(usize, Vec<u8>, Vec<u8>)>,
    gesture: u64,
}

impl Command<XmlDoc> for XmlAttrsCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, xml: &mut XmlDoc) {
        for (a, _, after) in &self.attrs {
            xml.set_attr_raw(self.elem, *a, after.clone());
        }
    }

    fn revert(&mut self, xml: &mut XmlDoc) {
        for (a, before, _) in self.attrs.iter().rev() {
            xml.set_attr_raw(self.elem, *a, before.clone());
        }
    }

    fn merge_key(&self) -> u64 {
        if self.gesture != 0 { self.gesture ^ ((self.elem as u64) << 20) ^ 0x6d75_6c74 } else { 0 }
    }

    /// The same element: the attributes it sets join this command's (an attribute already in it keeps its first `before`).
    fn merge_from(&mut self, next: &dyn Command<XmlDoc>) -> bool {
        match next.as_any().downcast_ref::<Self>() {
            Some(n) if n.elem == self.elem => {
                for (a, before, after) in &n.attrs {
                    match self.attrs.iter_mut().find(|(x, _, _)| x == a) {
                        Some(slot) => slot.2.clone_from(after),
                        None => self.attrs.push((*a, before.clone(), after.clone())),
                    }
                }

                true
            }

            _ => false,
        }
    }

    fn dirty_items(&self) -> Vec<u64> {
        vec![self.elem as u64]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A structural edit swaps the whole XmlDoc (element indices change), so it keeps snapshots like the legacy editor did.
struct XmlSnapshotCommand {
    name: String,
    before: Arc<XmlDoc>,
    after: Arc<XmlDoc>,
}

impl Command<XmlDoc> for XmlSnapshotCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, xml: &mut XmlDoc) {
        *xml = (*self.after).clone();
    }

    fn revert(&mut self, xml: &mut XmlDoc) {
        *xml = (*self.before).clone();
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A structural edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Remove,
    Duplicate,
    MoveUp,
    MoveDown,
    AddChild,
    AddAttr,
    RemoveAttr,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub struct XmlFileDocument {
    core: DocumentCore,
    history: CommandStack<XmlDoc>,
    source: Source,

    /// The project's loose folder: where a file of the packs is saved, under its path in the packs.
    loose_dir: PathBuf,
}

impl XmlFileDocument {
    /// # Errors
    ///
    /// The bytes are not an XML document.
    pub fn new(source: Source, bytes: Vec<u8>, loose_dir: PathBuf) -> Result<Self, String> {
        let xml = XmlDoc::parse(bytes).map_err(|error| error.to_string())?;
        Ok(Self { core: DocumentCore::new(), history: CommandStack::new(xml), source, loose_dir })
    }

    pub fn xml(&self) -> &XmlDoc {
        self.history.model()
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn default_save_path(&self) -> PathBuf {
        if self.source.vfs_path.is_empty() { self.source.disk.clone() } else { self.loose_dir.join(&self.source.vfs_path) }
    }

    /// .environment or .lighting: the kinds that light the scene.
    pub fn is_environment(&self) -> bool {
        matches!(self.kind().as_str(), "environment" | "lighting")
    }

    fn valid(&self, elem: usize, attr: usize) -> bool {
        self.xml().elements().get(elem).is_some_and(|e| attr < e.attrs.len())
    }

    /// The last `n` edits as one undo entry named `name` (a drag that edits two attributes at once: the sun's azimuth and elevation).
    pub fn join_last(&mut self, n: usize, name: &str) {
        self.history.join_last(n, name);
    }

    /// Sets an attribute to `raw` (already entity-encoded, as it is stored). `gesture` merges the commands of one drag into one entry (0: never merge).
    pub fn set_attr(&mut self, elem: usize, attr: usize, raw: Vec<u8>, gesture: u64) {
        if !self.valid(elem, attr) {
            return;
        }

        let before = self.xml().attr_raw(elem, attr).to_vec();
        if before == raw {
            return;
        }

        let name = format!("Edit {} @{}", self.xml().path_of(elem), self.xml().elements()[elem].attrs[attr].name);
        self.history.push(Box::new(XmlAttrCommand { name, elem, attr, before, after: raw, gesture }));
    }

    /// Sets several attributes of one element (raw, entity-encoded) as one undo entry; `gesture` merges a drag's frames into it.
    pub fn set_attrs(&mut self, elem: usize, values: Vec<(usize, Vec<u8>)>, gesture: u64) {
        let attrs = values
            .into_iter()
            .filter(|(a, _)| self.valid(elem, *a))
            .map(|(a, raw)| (a, self.xml().attr_raw(elem, a).to_vec(), raw))
            .filter(|(_, before, after)| before != after)
            .collect::<Vec<_>>();
        // Always this command (one attribute too): a drag whose frames change one or several attributes merges into one entry.
        if !attrs.is_empty() {
            let names = attrs.iter().map(|(a, _, _)| self.xml().elements()[elem].attrs[*a].name.clone()).collect::<Vec<_>>();
            let name = format!("Edit {} @{}", self.xml().path_of(elem), names.join(", @"));
            self.history.push(Box::new(XmlAttrsCommand { name, elem, attrs, gesture }));
        }
    }

    /// Parses the displayed value of an attribute, replaces it, formats it back in the number style of the original text.
    pub fn set_attr_text(&mut self, elem: usize, attr: usize, value: &str, gesture: u64) {
        if !self.valid(elem, attr) {
            return;
        }

        let quote = self.xml().elements()[elem].attrs[attr].quote;
        let v = parse_value(&text(&decode_entities(self.xml().attr_raw(elem, attr))));

        // Same number style as the original text; plain strings are taken as typed.
        let mut n = parse_value(value);
        if n.kind == v.kind {
            n.style = v.style;
        }

        let out = if n.kind == ValueKind::String { value.to_owned() } else { format_value(&n) };
        self.set_attr(elem, attr, encode_entities(out.as_bytes(), quote), gesture);
    }

    /// Structural edit; returns the element to select afterwards (`None`: none).
    ///
    /// # Errors
    ///
    /// Why the edit can't be made.
    pub fn structural(&mut self, op: Op, elem: usize, attr: usize, name: &str, value: &str) -> Result<Option<usize>, String> {
        let xml = self.xml();
        if elem >= xml.elements().len() {
            return Err("no such element".to_owned());
        }

        let path = xml.path_of(elem);
        let e = |error: wce_formats::xml_doc::XmlError| error.to_string();
        let (next, sel, label) = match op {
            Op::Remove => (xml.removed_element(elem).map_err(e)?, xml.elements()[elem].parent, format!("Delete {path}")),
            Op::Duplicate => {
                let (next, sel) = xml.duplicated_element(elem).map_err(e)?;
                (next, Some(sel), format!("Duplicate {path}"))
            }

            Op::MoveUp => (xml.moved_element(elem, -1).map_err(e)?, None, format!("Move up {path}")),
            Op::MoveDown => (xml.moved_element(elem, 1).map_err(e)?, None, format!("Move down {path}")),
            Op::AddChild => {
                let (next, sel) = xml.with_child(elem, name).map_err(e)?;
                (next, Some(sel), format!("Add <{name}> to {path}"))
            }

            Op::AddAttr => (xml.with_attr_added(elem, name, value).map_err(e)?, Some(elem), format!("Add @{name} to {path}")),
            Op::RemoveAttr => {
                let attr_name = xml.elements()[elem].attrs.get(attr).ok_or("no such attribute")?.name.clone();
                (xml.without_attr(elem, attr).map_err(e)?, Some(elem), format!("Remove @{attr_name} of {path}"))
            }
        };

        let before = Arc::new(xml.clone());
        self.history.push(Box::new(XmlSnapshotCommand { name: label, before, after: Arc::new(next) }));
        Ok(sel)
    }

    /// Adds `raw` (one element's text) as the last child of `parent`, one undo entry named `label`. Returns the new element.
    ///
    /// # Errors
    ///
    /// `raw` is not one element, or the parent has text content.
    pub fn add_child_text(&mut self, parent: usize, raw: &[u8], label: &str) -> Result<usize, String> {
        let xml = self.xml();
        if parent >= xml.elements().len() {
            return Err("no such element".to_owned());
        }

        let (next, sel) = xml.with_child_text(parent, raw).map_err(|e| e.to_string())?;
        let before = Arc::new(xml.clone());
        self.history.push(Box::new(XmlSnapshotCommand { name: label.to_owned(), before, after: Arc::new(next) }));
        Ok(sel)
    }

    /// Replaces an element's text (entity-encoded `raw`), one undo entry: a `ranged_property`'s curves.
    ///
    /// # Errors
    ///
    /// The element has child elements or no end tag.
    pub fn set_inner_text(&mut self, elem: usize, raw: &[u8], label: &str) -> Result<(), String> {
        let xml = self.xml();
        if elem >= xml.elements().len() {
            return Err("no such element".to_owned());
        }

        if xml.inner_text(elem).map_err(|e| e.to_string())? == raw {
            return Ok(());
        }

        let next = xml.with_inner_text(elem, raw).map_err(|e| e.to_string())?;
        let before = Arc::new(xml.clone());
        self.history.push(Box::new(XmlSnapshotCommand { name: label.to_owned(), before, after: Arc::new(next) }));
        Ok(())
    }

    /// Sets an attribute by name, as typed text in the number style of the value it replaces; a missing attribute is added (a structural
    /// edit). `gesture` merges a drag's edits of an existing attribute into one entry.
    ///
    /// # Errors
    ///
    /// The attribute could not be added.
    pub fn set_named(&mut self, elem: usize, name: &str, value: &str, gesture: u64) -> Result<(), String> {
        match self.xml().elements().get(elem).and_then(|_| self.xml().find_attr(elem, name)) {
            Some(a) => {
                self.set_attr_text(elem, a, value, gesture);
                Ok(())
            }

            None => self.structural(Op::AddAttr, elem, 0, name, value).map(|_| ()),
        }
    }

    /// An autosave copy of the file (`Document::autosave`) taken back: its text as one undoable edit over the file as opened, so the
    /// document is modified and Save writes the copy's text where it saves.
    ///
    /// # Errors
    ///
    /// The copy is not an XML document.
    pub fn restore_from(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let next = XmlDoc::parse_over(bytes, self.xml().origin_bytes()).map_err(|error| error.to_string())?;
        let before = Arc::new(self.xml().clone());
        self.history.push(Box::new(XmlSnapshotCommand { name: "Restore from autosave".to_owned(), before, after: Arc::new(next) }));
        Ok(())
    }

    /// Back to the file as first loaded (also undoes structural edits), clears the history.
    pub fn revert_all(&mut self) {
        let xml = self.history.model_mut();
        if xml.structural_edits() > 0 {
            if let Ok(original) = XmlDoc::parse(xml.origin_bytes().to_vec()) {
                *xml = original;
            }
        } else {
            xml.revert_all();
        }

        self.history.clear();
    }
}

impl Document for XmlFileDocument {
    fn core(&self) -> &DocumentCore {
        &self.core
    }

    fn core_mut(&mut self) -> &mut DocumentCore {
        &mut self.core
    }

    fn history(&self) -> &dyn History {
        &self.history
    }

    fn history_mut(&mut self) -> &mut dyn History {
        &mut self.history
    }

    /// The file name.
    fn title(&self) -> String {
        if self.source.vfs_path.is_empty() {
            self.source.disk.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            self.source.vfs_path.rsplit('/').next().unwrap_or_default().to_owned()
        }
    }

    /// environment, lighting, weather_definitions, vfx, xml.
    fn kind(&self) -> String {
        let t = self.title().to_ascii_lowercase();
        let kind = if t.len() > 12 && t.ends_with(".environment") {
            "environment"
        } else if t.len() > 9 && t.ends_with(".lighting") {
            "lighting"
        } else if self.source.vfs_path.starts_with("vfx/") {
            "vfx"
        } else if self.source.vfs_path.starts_with("weather/") {
            "weather_definitions"
        } else {
            "xml"
        };

        kind.to_owned()
    }

    fn modified(&self) -> bool {
        self.xml().modified()
    }

    /// vfx/ files and the weather definitions (the files the particle system reads), not .environment / .lighting.
    fn particle_file(&self) -> Option<String> {
        let path = &self.source.vfs_path;
        (path.starts_with("vfx/") || (path.starts_with("weather/") && !self.is_environment())).then(|| path.clone())
    }

    fn particle_bytes(&self) -> Vec<u8> {
        self.xml().save()
    }

    fn can_save(&self) -> bool {
        true
    }

    /// The file as saved (or as opened): its text again; not undoable (the history is cleared, as a structural edit's snapshot could not
    /// be replayed over it).
    fn revert(&mut self) -> Result<String, String> {
        self.revert_all();
        Ok(format!("{} as saved", self.title()))
    }

    fn save(&mut self, target: &SaveTarget) -> Result<(), String> {
        let to = if target.path.as_os_str().is_empty() { self.default_save_path() } else { target.path.clone() };
        let fail = |error: String| format!("save failed: {error}");
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        wce_foundation::files::write_replacing(&to, self.xml().save()).map_err(|e| fail(format!("cannot write {}: {e}", to.display())))?;

        // A game file's copy elsewhere (Save as): the project's file still lacks the edits, so the document stays unsaved.
        if !self.source.vfs_path.is_empty() && !wce_editor_core::document::same_path(&to, &self.default_save_path()) {
            return Ok(());
        }

        // The saved file becomes the new baseline.
        let bytes = std::fs::read(&to).map_err(|error| fail(error.to_string()))?;
        *self.history.model_mut() = XmlDoc::parse(bytes).map_err(|error| fail(error.to_string()))?;
        self.history.clear();
        if self.source.vfs_path.is_empty() {
            self.source.disk = to;
        }

        Ok(())
    }

    fn autosave_meta(&self) -> Option<AutosaveMeta> {
        let from_packs = !self.source.vfs_path.is_empty();
        let open = if from_packs { self.source.vfs_path.clone() } else { self.source.disk.to_string_lossy().into_owned() };
        Some(AutosaveMeta {
            kind: self.kind(),
            title: self.title(),
            target: self.default_save_path(),
            open,
            from_packs,
            inner: self.title(),
            ..AutosaveMeta::default()
        })
    }

    fn autosave(&mut self, dir: &std::path::Path) -> Result<(), String> {
        let to = dir.join(self.title());
        std::fs::write(&to, self.xml().save()).map_err(|e| format!("cannot write {}: {e}", to.display()))
    }

    /// Lights the scene through the weather tool, owns no entities.
    fn publish(&mut self, _: &mut RenderScene, _: LayerId) {}

    fn describe(&self, item: SourceRef) -> String {
        if (item.item as usize) < self.xml().elements().len() { self.xml().path_of(item.item as usize) } else { String::new() }
    }

    fn inspect(&mut self, item: SourceRef, ins: &mut dyn Inspector) {
        let e = item.item as usize;
        let Some(el) = self.xml().elements().get(e).cloned() else { return };
        ins.section(&format!("Attributes of <{}>", el.name));
        if el.attrs.is_empty() {
            ins.text("none", "(no attributes)", "");
        }

        let gesture_base = (u64::from(self.id()) << 40) ^ ((e as u64) << 8) ^ 0x7;
        for (a, attr) in el.attrs.iter().enumerate() {
            let mut v = parse_value(&text(&decode_entities(self.xml().attr_raw(e, a))));
            let label = attr.name.as_str();
            let changed = match v.kind {
                ValueKind::Bool => ins.edit_bool(label, label, &mut v.b),
                ValueKind::Int => ins.edit_int(label, label, &mut v.i, 0.2),
                ValueKind::Float => {
                    let speed = (v.f[0].abs() * 0.005).max(0.001);
                    ins.edit_float(label, label, &mut v.f[0], speed, -1e9, 1e9)
                }

                ValueKind::Rgb => edit_array::<3>(&mut v.f, |f| ins.edit_color3(label, label, f)),
                ValueKind::Argb => edit_array::<4>(&mut v.f, |f| ins.edit_color4(label, label, f)),
                ValueKind::Variance => edit_array::<2>(&mut v.f, |f| ins.edit_float2(label, label, f, 0.01)),
                ValueKind::Euler => edit_array::<3>(&mut v.f, |f| ins.edit_float3(label, label, f, 0.1)),
                ValueKind::String => ins.edit_string(label, label, &mut v.s),
            };

            if changed {
                self.set_attr(e, a, encode_entities(format_value(&v).as_bytes(), attr.quote), gesture_base ^ ((a as u64) << 52));
            }

            if ins.gesture_ended() {
                self.history.break_merge();
            }
        }
    }

    fn source_key(&self) -> String {
        self.source.vfs_path.clone()
    }

    fn file_path(&self) -> Option<PathBuf> {
        self.source.vfs_path.is_empty().then(|| self.source.disk.clone())
    }

    /// An .environment / .lighting file can light any scene.
    fn environment(&self) -> Option<EnvironmentParams> {
        (self.is_environment() && !self.is_component_format()).then(|| read_environment(self.xml()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Edits the first N components of a value through a fixed-size widget.
pub(crate) fn edit_array<const N: usize>(f: &mut [f32], edit: impl FnOnce(&mut [f32; N]) -> bool) -> bool {
    let mut a = [0.0f32; N];
    for (d, s) in a.iter_mut().zip(f.iter()) {
        *d = *s;
    }

    let changed = edit(&mut a);
    for (d, s) in f.iter_mut().zip(a) {
        *d = s;
    }

    changed
}
