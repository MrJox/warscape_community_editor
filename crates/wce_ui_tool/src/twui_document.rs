//! A `.twui.xml` layout (Three Kingdoms, Warhammer III) as an editor document: the lossless XmlDoc on an undo stack, saved byte for byte
//! but for the edited spans. Attribute edits are commands on one attribute; the tree edits (`wce_ui_model::twui`) swap the document,
//! as snapshots. A selected component is the item of its GUID ([`TwuiDocument::item_of`]), which survives the tree edits.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use wce_editor_core::autosave::AutosaveMeta;
use wce_editor_core::command::{Command, CommandStack, History};
use wce_editor_core::document::{Document, DocumentCore, SaveTarget};
use wce_editor_core::inspector::Inspector;
use wce_formats::xml_doc::{XmlDoc, decode_entities};
use wce_scene::render_scene::{LayerId, RenderScene, SourceRef};
use wce_ui_model::twui::{self, TreeNode, TwuiIndex};

use crate::document::Source;

struct AttrCommand {
    name: String,
    elem: usize,
    attr: usize,
    before: Vec<u8>,
    after: Vec<u8>,
    gesture: u64,
}

impl Command<XmlDoc> for AttrCommand {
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

/// A tree edit: the whole document before and after. Those of one gesture (an id being typed) merge.
struct SnapshotCommand {
    name: String,
    before: Arc<XmlDoc>,
    after: Arc<XmlDoc>,
    gesture: u64,
}

impl Command<XmlDoc> for SnapshotCommand {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn apply(&mut self, xml: &mut XmlDoc) {
        *xml = (*self.after).clone();
    }

    fn revert(&mut self, xml: &mut XmlDoc) {
        *xml = (*self.before).clone();
    }

    fn merge_key(&self) -> u64 {
        self.gesture
    }

    fn merge_from(&mut self, next: &dyn Command<XmlDoc>) -> bool {
        let Some(next) = next.as_any().downcast_ref::<Self>() else { return false };
        self.after = next.after.clone();
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Attributes that hold GUIDs the layout links by: shown, not edited (the tree edits keep them consistent).
const GUID_ATTRS: [&str; 7] =
    ["this", "uniqueguid", "currentstate", "defaultstate", "componentimage", "transition_m_target_state", "maskimage"];

/// Where a layout's components are, which the panels, the canvas and the Inspector ask for in every frame.
struct Parts {
    index: Rc<TwuiIndex>,
    tree: Option<Rc<TreeNode>>,

    /// The GUID of each selection item.
    guids: HashMap<u64, String>,
}

pub struct TwuiDocument {
    core: DocumentCore,
    history: CommandStack<XmlDoc>,
    source: Source,

    /// The project's loose folder: where a layout of the packs is saved, under its path in the packs.
    loose_dir: PathBuf,

    /// Kept until the next edit: the history's version they are of.
    parts: RefCell<Option<(u64, Rc<Parts>)>>,
}

/// Whether the editor can show the layout.
fn check(xml: &XmlDoc) -> Result<(), String> {
    let ix = TwuiIndex::of(xml);
    if ix.hierarchy.is_none() || ix.components.is_none() {
        return Err("not a .twui.xml layout: no <hierarchy> or <components>".to_owned());
    }

    twui::check_depth(xml)
}

impl TwuiDocument {
    /// # Errors
    ///
    /// The bytes are not XML, or not a layout, or its components are nested too deep.
    pub fn new(source: Source, bytes: Vec<u8>, loose_dir: PathBuf) -> Result<Self, String> {
        let xml = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
        check(&xml)?;
        Ok(Self { core: DocumentCore::new(), history: CommandStack::new(xml), source, loose_dir, parts: RefCell::new(None) })
    }

    pub fn xml(&self) -> &XmlDoc {
        self.history.model()
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    fn parts(&self) -> Rc<Parts> {
        let at = self.history.version();
        let mut kept = self.parts.borrow_mut();
        if let Some((_, parts)) = kept.as_ref().filter(|(of, _)| *of == at) {
            return parts.clone();
        }

        let index = TwuiIndex::of(self.xml());
        let parts = Rc::new(Parts {
            tree: index.tree(self.xml()).map(Rc::new),
            guids: index.nodes.keys().map(|g| (Self::item_of(g), g.clone())).collect(),
            index: Rc::new(index),
        });
        *kept = Some((at, parts.clone()));
        parts
    }

    /// Where the components are, as edited now.
    pub fn index(&self) -> Rc<TwuiIndex> {
        self.parts().index.clone()
    }

    /// The layout's own version number (`<layout version>`).
    pub fn version(&self) -> Option<u32> {
        self.parts().index.version(self.xml())
    }

    pub fn tree(&self) -> Option<Rc<TreeNode>> {
        self.parts().tree.clone()
    }

    /// The selection item of a component: its GUID hashed (FNV-1a), never 0.
    pub fn item_of(guid: &str) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in guid.bytes() {
            h ^= u64::from(b.to_ascii_uppercase());
            h = h.wrapping_mul(0x0100_0000_01b3);
        }

        h | 1
    }

    /// The GUID of a selection item, if a component of the hierarchy has it.
    pub fn guid_of_item(&self, item: u64) -> Option<String> {
        self.parts().guids.get(&item).cloned()
    }

    /// A component's `id` (what the tree shows its element as, when it is UIEd's).
    pub fn describe_guid(&self, guid: &str) -> Option<String> {
        let ix = self.index();
        ix.comps
            .get(guid)
            .and_then(|&c| self.xml().get(c, "id"))
            .or_else(|| ix.nodes.get(guid).map(|&n| self.xml().elements()[n].name.clone()))
    }

    /// The saved bytes: the file with every edit.
    pub fn bytes(&self) -> Vec<u8> {
        self.xml().save()
    }

    pub fn default_save_path(&self) -> PathBuf {
        if self.source.vfs_path.is_empty() { self.source.disk.clone() } else { self.loose_dir.join(&self.source.vfs_path) }
    }

    /// An autosave copy of the layout (`Document::autosave`) taken back: its text as one undoable edit over the file as opened, so the
    /// document is modified and Save writes the copy's text where it saves.
    ///
    /// # Errors
    ///
    /// The copy is not a layout.
    pub fn restore_from(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let after = XmlDoc::parse_over(bytes, self.xml().origin_bytes()).map_err(|e| e.to_string())?;
        check(&after)?;
        let (before, after) = (Arc::new(self.xml().clone()), Arc::new(after));
        self.history.push(Box::new(SnapshotCommand { name: "Restore from autosave".to_owned(), before, after, gesture: 0 }));
        Ok(())
    }

    /// A tree edit as one undo step: `f` gets the document and returns the new one (and a GUID to select). An edit that changes nothing is
    /// no step; those of one `gesture` (not 0) merge.
    pub fn tree_edit(
        &mut self,
        name: &str,
        gesture: u64,
        f: impl FnOnce(&XmlDoc) -> Result<(XmlDoc, Option<String>), String>,
    ) -> Result<Option<String>, String> {
        let before = Arc::new(self.xml().clone());
        let (after, select) = f(&before)?;
        if after.save() != before.save() {
            self.history.push(Box::new(SnapshotCommand { name: name.to_owned(), before, after: Arc::new(after), gesture }));
        }

        Ok(select)
    }

    pub fn add_child(&mut self, parent: &str, id: &str) -> Result<Option<String>, String> {
        self.tree_edit("Add component", 0, |d| twui::add_child(d, parent, id).map(|(d, g)| (d, Some(g))))
    }

    pub fn duplicate(&mut self, guid: &str) -> Result<Option<String>, String> {
        self.tree_edit("Duplicate component", 0, |d| twui::duplicate(d, guid).map(|(d, g)| (d, Some(g))))
    }

    pub fn delete(&mut self, guid: &str) -> Result<Option<String>, String> {
        self.tree_edit("Delete component", 0, |d| twui::delete(d, guid).map(|d| (d, None)))
    }

    pub fn move_node(&mut self, guid: &str, parent: &str, before: Option<&str>) -> Result<Option<String>, String> {
        let g = guid.to_owned();
        self.tree_edit("Move component", 0, |d| twui::move_node(d, guid, parent, before).map(|d| (d, Some(g))))
    }

    pub fn rename(&mut self, guid: &str, id: &str) -> Result<Option<String>, String> {
        self.rename_step(guid, id, 0)
    }

    fn rename_step(&mut self, guid: &str, id: &str, gesture: u64) -> Result<Option<String>, String> {
        let g = guid.to_owned();
        self.tree_edit("Rename component", gesture, |d| twui::rename(d, guid, id).map(|d| (d, Some(g))))
    }

    /// Sets an attribute's value (encoded here, `twui::encode_value`), as one undo step; drags of one gesture merge.
    pub fn set_attr(&mut self, elem: usize, attr: usize, value: &str, gesture: u64) {
        let xml = self.xml();
        let Some(a) = xml.elements().get(elem).and_then(|el| el.attrs.get(attr)) else { return };
        let before = xml.attr_raw(elem, attr).to_vec();
        let after = twui::encode_value(value, a.quote).into_bytes();
        if before == after {
            return;
        }

        let name = format!("Set {}", a.name);
        self.history.push(Box::new(AttrCommand { name, elem, attr, before, after, gesture }));
    }

    /// One element's attributes as Inspector rows: GUID links read-only, `true`/`false` as a check box, the rest as text.
    fn attr_rows(&mut self, ins: &mut dyn Inspector, elem: usize, prefix: &str, gesture_base: u64, skip: &[&str]) {
        let attrs: Vec<(usize, String, String)> = self.xml().elements()[elem]
            .attrs
            .iter()
            .enumerate()
            .map(|(i, a)| (i, a.name.clone(), String::from_utf8_lossy(&decode_entities(self.xml().attr_raw(elem, i))).into_owned()))
            .collect();
        for (i, name, value) in attrs {
            if skip.contains(&name.as_str()) {
                continue;
            }

            let field = format!("{prefix}#{elem}.{name}");
            let gesture = gesture_base ^ ((elem as u64) << 16) ^ (i as u64) | 1;
            if GUID_ATTRS.contains(&name.as_str()) {
                ins.hint("A GUID the layout links by: the tree edits keep it consistent.");
                ins.text(&field, &name, &value);
                continue;
            }

            if value == "true" || value == "false" {
                let mut b = value == "true";
                if ins.edit_bool(&field, &name, &mut b) {
                    self.set_attr(elem, i, if b { "true" } else { "false" }, 0);
                }

                continue;
            }

            let mut v = value.clone();
            if ins.edit_string(&field, &name, &mut v) && v != value {
                self.set_attr(elem, i, &v, gesture);
            }

            if ins.gesture_ended() {
                self.history.break_merge();
            }
        }
    }
}

impl Document for TwuiDocument {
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

    fn title(&self) -> String {
        if self.source.vfs_path.is_empty() {
            self.source.disk.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            self.source.vfs_path.rsplit('/').next().unwrap_or_default().to_owned()
        }
    }

    fn kind(&self) -> String {
        "twui_layout".to_owned()
    }

    fn modified(&self) -> bool {
        self.xml().modified()
    }

    fn can_save(&self) -> bool {
        true
    }

    /// An empty target saves where the file came from: a file on disk in place, a layout of the packs as a loose file under the project
    /// (never into the game's packs). The saved file becomes the new baseline.
    fn save(&mut self, target: &SaveTarget) -> Result<(), String> {
        let to = if target.path.as_os_str().is_empty() { self.default_save_path() } else { target.path.clone() };
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        wce_foundation::files::write_replacing(&to, self.bytes()).map_err(|e| format!("cannot write {}: {e}", to.display()))?;

        // A game file's copy elsewhere (Save as): the project's file still lacks the edits, so the document stays unsaved.
        if !self.source.vfs_path.is_empty() && !wce_editor_core::document::same_path(&to, &self.default_save_path()) {
            return Ok(());
        }

        let bytes = std::fs::read(&to).map_err(|e| format!("cannot read {} back: {e}", to.display()))?;
        *self.history.model_mut() = XmlDoc::parse(bytes).map_err(|e| e.to_string())?;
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

    fn autosave(&mut self, dir: &Path) -> Result<(), String> {
        let to = dir.join(self.title());
        std::fs::write(&to, self.bytes()).map_err(|e| format!("cannot write {}: {e}", to.display()))
    }

    fn publish(&mut self, _: &mut RenderScene, _: LayerId) {}

    fn source_key(&self) -> String {
        self.source.vfs_path.clone()
    }

    fn file_path(&self) -> Option<PathBuf> {
        self.source.vfs_path.is_empty().then(|| self.source.disk.clone())
    }

    fn describe(&self, item: SourceRef) -> String {
        self.guid_of_item(item.item).and_then(|g| self.describe_guid(&g)).unwrap_or_default()
    }

    /// The selected component: its attributes (the `id` renames it in both sections), then each state's and each image's.
    fn inspect(&mut self, item: SourceRef, ins: &mut dyn Inspector) {
        let Some(g) = self.guid_of_item(item.item) else { return };
        let c = match twui::component_of(&self.index(), &g) {
            Ok(c) => c,
            Err(m) => {
                ins.section("Component");
                ins.warning_note(&m);
                return;
            }
        };

        let base = (u64::from(self.id()) << 40) ^ item.item.rotate_left(13);
        let el = self.xml().elements()[c].clone();
        ins.section(&format!("Component <{}>", el.name));
        let id = self.xml().get(c, "id").unwrap_or_default();
        let mut new_id = id.clone();
        ins.hint("The component's id; renaming also renames its elements in both sections, as UIEd does.");
        if ins.edit_string(&format!("component#{c}.id"), "id", &mut new_id) && new_id != id {
            // An empty box while typing is refused: the component keeps the id it has. A rename moves no element: `c` stays.
            let _ = self.rename_step(&g, &new_id, base | 1);
        }

        if ins.gesture_ended() {
            self.history.break_merge();
        }

        self.attr_rows(ins, c, "component", base, &["id"]);

        // States and images: the children of <states> and <componentimages>.
        for (container, title) in [("states", "State"), ("componentimages", "Image")] {
            let Some(&list) = self.xml().elements()[c].children.iter().find(|&&k| self.xml().elements()[k].name == container) else {
                continue;
            };
            let kids = self.xml().elements()[list].children.clone();
            for k in kids {
                let label = self
                    .xml()
                    .get(k, "name")
                    .or_else(|| self.xml().get(k, "imagepath"))
                    .unwrap_or_else(|| self.xml().elements()[k].name.clone());
                ins.section(&format!("{title} {label}"));
                self.attr_rows(ins, k, container, base, &[]);
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use wce_editor_core::inspector::InspectTarget;

    use super::*;

    const FILE: &str = r##"<layout version="135">
	<hierarchy>
		<root this="R">
			<a this="A"/>
			<b this="B"/>
		</root>
	</hierarchy>
	<components>
		<root this="R" id="root"/>
		<a this="A" id="a" maskimage="M" comment="fealty&#10;x &gt; 1&#x1F;"/>
		<b this="B" id="b"/>
	</components>
</layout>
"##;

    fn doc() -> TwuiDocument {
        let source = Source { vfs_path: "ui/x.twui.xml".to_owned(), ..Default::default() };
        TwuiDocument::new(source, FILE.as_bytes().to_vec(), PathBuf::new()).expect("a layout")
    }

    fn text(d: &TwuiDocument) -> String {
        String::from_utf8(d.bytes()).expect("utf-8")
    }

    fn set(d: &mut TwuiDocument, guid: &str, name: &str, value: &str) {
        let c = TwuiIndex::of(d.xml()).comps[guid];
        let a = d.xml().find_attr(c, name).expect("the attribute");
        d.set_attr(c, a, value, 0);
    }

    /// An Inspector that types `typed` into the row `label`, and lists the text rows it could edit.
    #[derive(Default)]
    struct Typing {
        label: &'static str,
        typed: Option<&'static str>,
        ended: bool,
        editable: Vec<String>,
    }

    impl Inspector for Typing {
        fn target(&self) -> InspectTarget {
            InspectTarget::default()
        }

        fn set_target(&mut self, _: InspectTarget) {}

        fn section(&mut self, _: &str) {}

        fn text(&mut self, _: &str, _: &str, _: &str) {}

        fn edit_float(&mut self, _: &str, _: &str, _: &mut f32, _: f32, _: f32, _: f32) -> bool {
            false
        }

        fn edit_float3(&mut self, _: &str, _: &str, _: &mut [f32; 3], _: f32) -> bool {
            false
        }

        fn edit_float2(&mut self, _: &str, _: &str, _: &mut [f32; 2], _: f32) -> bool {
            false
        }

        fn edit_int(&mut self, _: &str, _: &str, _: &mut i64, _: f32) -> bool {
            false
        }

        fn edit_color3(&mut self, _: &str, _: &str, _: &mut [f32; 3]) -> bool {
            false
        }

        fn edit_color4(&mut self, _: &str, _: &str, _: &mut [f32; 4]) -> bool {
            false
        }

        fn edit_bool(&mut self, _: &str, _: &str, _: &mut bool) -> bool {
            false
        }

        fn edit_string(&mut self, _: &str, label: &str, v: &mut String) -> bool {
            self.editable.push(label.to_owned());
            let Some(t) = self.typed.filter(|_| label == self.label) else { return false };
            *v = t.to_owned();
            true
        }

        fn edit_choice(&mut self, _: &str, _: &str, _: &mut i32, _: &[String]) -> bool {
            false
        }

        fn gesture_ended(&mut self) -> bool {
            self.ended
        }
    }

    fn type_id(d: &mut TwuiDocument, typed: Option<&'static str>, ended: bool) {
        let a = SourceRef { item: TwuiDocument::item_of("A"), ..Default::default() };
        d.inspect(a, &mut Typing { label: "id", typed, ended, ..Default::default() });
    }

    #[test]
    fn a_value_keeps_its_character_references() {
        let mut d = doc();
        set(&mut d, "A", "comment", "fealty&#10;x > 12&#x1F;");
        assert_eq!(text(&d), FILE.replace("&gt; 1&#", "&gt; 12&#"));

        // What only looks like one, and a line break.
        set(&mut d, "A", "comment", "a & b &#; &#q; \"<c>\"\n");
        assert!(text(&d).contains("comment=\"a &amp; b &amp;#; &amp;#q; &quot;&lt;c&gt;&quot;&#10;\""), "{}", text(&d));
    }

    #[test]
    fn an_edit_that_changes_nothing_is_no_step() {
        let mut d = doc();
        d.move_node("B", "R", None).expect("moved");
        d.rename("A", "a").expect("renamed");
        assert!(!d.modified() && !d.history().can_undo());

        // Nor does it make an unsaved change count as saved.
        set(&mut d, "A", "comment", "new");
        d.move_node("B", "R", None).expect("moved");
        assert!(d.modified());
    }

    #[test]
    fn typing_an_id_is_one_step() {
        let mut d = doc();
        for typed in ["ab", "abc", "abc d"] {
            type_id(&mut d, Some(typed), false);
        }

        assert!(text(&d).contains("<abc_d this=\"A\"/>") && text(&d).contains("id=\"abc d\""), "{}", text(&d));
        type_id(&mut d, None, true);
        type_id(&mut d, Some("z"), false);
        d.history_mut().undo();
        assert!(text(&d).contains("id=\"abc d\""), "the next typing is a step of its own: {}", text(&d));
        d.history_mut().undo();
        assert_eq!(text(&d), FILE);
    }

    #[test]
    fn a_copy_saved_elsewhere_leaves_the_document_unsaved() {
        let dir = std::env::temp_dir().join(format!("wce_twui_save_{}", std::process::id()));
        let source = Source { vfs_path: "ui/x.twui.xml".to_owned(), ..Default::default() };
        let mut d = TwuiDocument::new(source, FILE.as_bytes().to_vec(), dir.join("loose")).expect("a layout");
        set(&mut d, "A", "comment", "new");
        let copy = dir.join("copy.twui.xml");
        d.save(&SaveTarget { path: copy.clone() }).expect("the copy");
        assert!(d.modified() && d.history().can_undo());
        assert_eq!(std::fs::read(&copy).expect("written"), d.bytes());

        d.save(&SaveTarget::default()).expect("saved");
        assert!(!d.modified());
        assert_eq!(std::fs::read(dir.join("loose/ui/x.twui.xml")).expect("written"), d.bytes());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_tree_follows_every_edit() {
        let names = |d: &TwuiDocument| d.tree().expect("a tree").children.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        let mut d = doc();
        assert_eq!(names(&d), ["a", "b"]);
        assert!(Rc::ptr_eq(&d.index(), &d.index()), "kept until an edit");
        d.delete("A").expect("deleted");
        assert_eq!(names(&d), ["b"]);
        assert_eq!(d.guid_of_item(TwuiDocument::item_of("A")), None);
        d.history_mut().undo();
        assert_eq!(names(&d), ["a", "b"]);
        assert_eq!(d.guid_of_item(TwuiDocument::item_of("A")).as_deref(), Some("A"));
    }

    #[test]
    fn an_autosave_copy_is_taken_back_as_one_step() {
        let dir = std::env::temp_dir().join(format!("wce_twui_autosave_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let mut d = doc();
        set(&mut d, "A", "comment", "new");
        d.autosave(&dir).expect("a copy");
        let bytes = std::fs::read(dir.join(d.autosave_meta().expect("autosaved").inner)).expect("written");
        assert!(d.modified() && bytes == d.bytes());

        let mut again = doc();
        assert!(again.restore_from(b"<layout/>".to_vec()).is_err() && !again.modified());
        again.restore_from(bytes).expect("a layout");
        assert!(again.modified() && again.bytes() == d.bytes());
        again.revert().expect("as opened");
        assert!(!again.modified());
        assert_eq!(text(&again), FILE);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn guid_links_are_not_edited() {
        let mut ins = Typing::default();
        doc().inspect(SourceRef { item: TwuiDocument::item_of("A"), ..Default::default() }, &mut ins);
        assert_eq!(ins.editable, ["id", "comment"]);
    }
}
