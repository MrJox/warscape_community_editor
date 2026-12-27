//! The `.twui.xml` tree edits (`wce_ui_model::twui`): both sections change together, the rest of the file stays byte for byte, and
//! the layout stays whole (`problems` is empty).

use wce_formats::xml_doc::XmlDoc;
use wce_ui_model::twui::{self, TwuiIndex};

/// A layout as UIEd writes it (CRLF, tabs): root > panel > (button, label).
const FILE: &str = "<?xml version=\"1.0\"?>\r\n\
<!--Layout created with UIEd.  Hand edit at your peril!-->\r\n\
<layout\r\n\
\tversion=\"135\"\r\n\
\tcomment=\"\"\r\n\
\tprecache_condition=\"\">\r\n\
\t<hierarchy>\r\n\
\t\t<root this=\"00000000-0000-0000-0000000000000001\">\r\n\
\t\t\t<panel this=\"00000000-0000-0000-0000000000000002\">\r\n\
\t\t\t\t<button this=\"00000000-0000-0000-0000000000000003\"/>\r\n\
\t\t\t\t<label this=\"00000000-0000-0000-0000000000000004\"/>\r\n\
\t\t\t</panel>\r\n\
\t\t</root>\r\n\
\t</hierarchy>\r\n\
\t<components>\r\n\
\t\t<root\r\n\
\t\t\tthis=\"00000000-0000-0000-0000000000000001\"\r\n\
\t\t\tid=\"root\"\r\n\
\t\t\tuniqueguid=\"00000000-0000-0000-0000000000000001\"/>\r\n\
\t\t<panel\r\n\
\t\t\tthis=\"00000000-0000-0000-0000000000000002\"\r\n\
\t\t\tid=\"panel\"\r\n\
\t\t\tuniqueguid=\"00000000-0000-0000-0000000000000002\"\r\n\
\t\t\tcurrentstate=\"00000000-0000-0000-00000000000000A2\"\r\n\
\t\t\tdefaultstate=\"00000000-0000-0000-00000000000000A2\">\r\n\
\t\t\t<states>\r\n\
\t\t\t\t<newstate\r\n\
\t\t\t\t\tthis=\"00000000-0000-0000-00000000000000A2\"\r\n\
\t\t\t\t\tname=\"NewState\"\r\n\
\t\t\t\t\tuniqueguid=\"00000000-0000-0000-00000000000000A2\"/>\r\n\
\t\t\t</states>\r\n\
\t\t</panel>\r\n\
\t\t<button\r\n\
\t\t\tthis=\"00000000-0000-0000-0000000000000003\"\r\n\
\t\t\tid=\"button\"\r\n\
\t\t\tuniqueguid=\"00000000-0000-0000-0000000000000003\"/>\r\n\
\t\t<label\r\n\
\t\t\tthis=\"00000000-0000-0000-0000000000000004\"\r\n\
\t\t\tid=\"label\"\r\n\
\t\t\tuniqueguid=\"00000000-0000-0000-0000000000000004\"/>\r\n\
\t</components>\r\n\
</layout>\r\n";

const ROOT: &str = "00000000-0000-0000-0000000000000001";
const PANEL: &str = "00000000-0000-0000-0000000000000002";
const BUTTON: &str = "00000000-0000-0000-0000000000000003";
const LABEL: &str = "00000000-0000-0000-0000000000000004";

fn doc() -> XmlDoc {
    XmlDoc::parse(FILE.as_bytes().to_vec()).expect("parses")
}

fn text(d: &XmlDoc) -> String {
    String::from_utf8(d.save()).expect("utf-8")
}

fn names(d: &XmlDoc, guid: &str) -> Vec<String> {
    let t = twui::tree(d).expect("a tree");
    fn find<'a>(n: &'a twui::TreeNode, g: &str) -> Option<&'a twui::TreeNode> {
        if n.guid == g { Some(n) } else { n.children.iter().find_map(|c| find(c, g)) }
    }

    find(&t, guid).expect("node").children.iter().map(|c| c.name.clone()).collect()
}

fn whole(d: &XmlDoc) {
    assert!(twui::problems(d).is_empty(), "{:?}\n{}", twui::problems(d), text(d));
    assert!(text(d).contains("\r\n") && !text(d).replace("\r\n", "").contains('\n'), "line breaks stay CRLF:\n{}", text(d));
}

#[test]
fn reads_the_layout() {
    let d = doc();
    assert!(twui::looks_like_twui(FILE.as_bytes()));
    assert!(!twui::looks_like_twui(b"<environment_file serialise_version='12'/>"));
    assert_eq!(twui::version(&d), Some(135));
    assert_eq!(names(&d, PANEL), ["button", "label"]);
    assert_eq!(text(&d), FILE);
    whole(&d);
    let g = twui::new_guid();
    assert_eq!(g.len(), 35, "{g}");
    assert_ne!(g, twui::new_guid());
}

#[test]
fn add_child_writes_both_sections() {
    let (d, g) = twui::add_child(&doc(), BUTTON, "icon").expect("added");
    whole(&d);
    assert_eq!(names(&d, BUTTON), ["icon"]);
    let t = text(&d);
    assert!(t.contains(&format!("\t\t\t\t<button this=\"{BUTTON}\">\r\n\t\t\t\t\t<icon this=\"{g}\"/>\r\n\t\t\t\t</button>\r\n")), "{t}");
    let ix = TwuiIndex::of(&d);
    let c = ix.comps[&g];
    assert_eq!(d.get(c, "id").as_deref(), Some("icon"));
    assert!(t.ends_with("\t\t\t</states>\r\n\t\t</icon>\r\n\t</components>\r\n</layout>\r\n"), "{t}");

    // A second child goes after the first, at its indentation.
    let (d2, g2) = twui::add_child(&d, BUTTON, "2nd").expect("added");
    whole(&d2);
    assert_eq!(names(&d2, BUTTON), ["icon", "_2nd"]);
    assert_eq!(d2.get(TwuiIndex::of(&d2).comps[&g2], "id").as_deref(), Some("2nd"));
}

#[test]
fn delete_removes_the_subtree_and_its_components() {
    let d = twui::delete(&doc(), PANEL).expect("deleted");
    whole(&d);
    let t = text(&d);
    assert!(!t.contains(PANEL) && !t.contains(BUTTON) && !t.contains(LABEL), "{t}");
    assert!(t.contains(&format!("\t\t<root this=\"{ROOT}\"/>\r\n\t</hierarchy>")), "the root closes itself: {t}");
    assert!(twui::delete(&doc(), ROOT).is_err());

    // One of two children: the other stays, the parent stays open.
    let d = twui::delete(&doc(), BUTTON).expect("deleted");
    whole(&d);
    assert_eq!(names(&d, PANEL), ["label"]);
    assert_eq!(
        text(&d),
        FILE.replace(&format!("\t\t\t\t<button this=\"{BUTTON}\"/>\r\n"), "")
            .replace(&format!("\t\t<button\r\n\t\t\tthis=\"{BUTTON}\"\r\n\t\t\tid=\"button\"\r\n\t\t\tuniqueguid=\"{BUTTON}\"/>\r\n"), "")
    );
}

#[test]
fn duplicate_copies_with_new_guids() {
    let (d, g) = twui::duplicate(&doc(), PANEL).expect("duplicated");
    whole(&d);
    assert_eq!(names(&d, ROOT), ["panel", "panel"]);
    let ix = TwuiIndex::of(&d);
    let c = ix.comps[&g];
    let state = d.get(c, "currentstate").expect("a state");
    assert_ne!(state, "00000000-0000-0000-00000000000000A2", "the state's GUID is new");
    assert_eq!(d.get(c, "defaultstate"), Some(state.clone()), "and both references follow it");
    assert!(text(&d).contains(&format!("this=\"{state}\"")));
    assert_eq!(ix.nodes.len(), 7);
    assert!(twui::duplicate(&doc(), ROOT).is_err());
}

#[test]
fn move_reorders_and_reparents() {
    // Reorder: label before button.
    let d = twui::move_node(&doc(), LABEL, PANEL, Some(BUTTON)).expect("moved");
    whole(&d);
    assert_eq!(names(&d, PANEL), ["label", "button"]);

    // Reparent: button under root, last; its lines re-indented.
    let d = twui::move_node(&doc(), BUTTON, ROOT, None).expect("moved");
    whole(&d);
    assert_eq!(names(&d, ROOT), ["panel", "button"]);
    assert!(text(&d).contains(&format!("\t\t\t</panel>\r\n\t\t\t<button this=\"{BUTTON}\"/>\r\n\t\t</root>")), "{}", text(&d));

    // Into a leaf: the leaf opens; its only child out again: it closes.
    let d = twui::move_node(&doc(), LABEL, BUTTON, None).expect("moved");
    whole(&d);
    assert_eq!(names(&d, BUTTON), ["label"]);
    let back = twui::move_node(&d, LABEL, PANEL, None).expect("moved back");
    whole(&back);
    assert_eq!(text(&back), FILE, "out and back is the file again");

    assert!(twui::move_node(&doc(), PANEL, BUTTON, None).is_err(), "not into its own subtree");
    assert!(twui::move_node(&doc(), ROOT, PANEL, None).is_err());
}

#[test]
fn rename_renames_both_elements() {
    let d = twui::rename(&doc(), PANEL, "main panel").expect("renamed");
    whole(&d);
    let t = text(&d);
    assert!(t.contains(&format!("<main_panel this=\"{PANEL}\">")) && t.contains("</main_panel>\r\n\t\t</root>"), "{t}");
    assert!(t.contains("id=\"main panel\""), "{t}");
    assert!(!t.contains("<panel"), "{t}");
}

#[test]
fn a_move_to_its_own_place_changes_nothing() {
    // An attribute edit is pending: the document stays modified, with the edit in its bytes.
    let mut d = doc();
    let c = TwuiIndex::of(&d).comps[LABEL];
    d.set(c, "id", "caption");
    let edited = text(&d);
    for (guid, before) in [(LABEL, None), (LABEL, Some(LABEL)), (BUTTON, Some(LABEL))] {
        let same = twui::move_node(&d, guid, PANEL, before).expect("moved");
        assert!(same.modified(), "{guid} before {before:?}: the attribute edit is not saved yet");
        assert_eq!(text(&same), edited, "{guid} before {before:?}");
    }
}

/// [`FILE`] with a comment above the panel's button.
fn commented() -> String {
    FILE.replace("\t\t\t\t<button this=", "\t\t\t\t<!-- the way out -->\r\n\t\t\t\t<button this=")
}

#[test]
fn an_only_child_leaves_the_comments_beside_it() {
    let file = commented()
        .replace(&format!("\t\t\t\t<label this=\"{LABEL}\"/>\r\n"), "")
        .replace("</panel>\r\n\t\t</root>", &format!("</panel>\r\n\t\t\t<label this=\"{LABEL}\"/>\r\n\t\t</root>"));
    let d = XmlDoc::parse(file.clone().into_bytes()).expect("parses");
    whole(&d);
    assert_eq!(names(&d, PANEL), ["button"]);

    let gone = twui::delete(&d, BUTTON).expect("deleted");
    whole(&gone);
    assert!(text(&gone).contains("\t\t\t\t<!-- the way out -->\r\n\t\t\t</panel>"), "{}", text(&gone));

    let moved = twui::move_node(&d, BUTTON, ROOT, None).expect("moved");
    whole(&moved);
    assert!(text(&moved).contains("<!-- the way out -->"), "{}", text(&moved));
    let back = twui::move_node(&moved, BUTTON, PANEL, None).expect("moved back");
    assert_eq!(text(&back), file, "out and back is the file again");
}

/// [`FILE`] with a second button of the first one's GUID in both sections, right under the root (`inside`: under the panel too).
fn twice(inside: bool) -> XmlDoc {
    let leaf = format!("<button this=\"{BUTTON}\"/>\r\n");
    let comp = format!("\t\t<button\r\n\t\t\tthis=\"{BUTTON}\"\r\n\t\t\tid=\"button\"\r\n\t\t\tuniqueguid=\"{BUTTON}\"/>\r\n");
    let (under_panel, under_root) = ("\t\t\t</panel>\r\n", "\t\t</root>\r\n\t</hierarchy>");
    let file = if inside {
        FILE.replace(under_panel, &format!("\t\t\t\t{leaf}{under_panel}"))
    } else {
        FILE.replace(under_root, &format!("\t\t\t{leaf}{under_root}"))
    };
    XmlDoc::parse(file.replace(&comp, &comp.repeat(2)).into_bytes()).expect("parses")
}

#[test]
fn components_that_share_a_guid() {
    // Both under the deleted one: both components go.
    let d = twui::delete(&twice(true), PANEL).expect("deleted");
    whole(&d);
    assert!(!text(&d).contains(BUTTON), "{}", text(&d));

    // One outside: it keeps its components.
    let d = twui::delete(&twice(false), PANEL).expect("deleted");
    assert_eq!(names(&d, ROOT), ["button"]);
    assert_eq!(text(&d).matches(&format!("uniqueguid=\"{BUTTON}\"")).count(), 2, "{}", text(&d));

    // Which of the two is meant is not known: refused.
    let d = twice(false);
    for r in [
        twui::delete(&d, BUTTON).err(),
        twui::rename(&d, BUTTON, "other").err(),
        twui::move_node(&d, BUTTON, ROOT, None).err(),
        twui::move_node(&d, LABEL, BUTTON, None).err(),
        twui::duplicate(&d, BUTTON).err(),
        twui::duplicate(&d, PANEL).err(),
        twui::add_child(&d, BUTTON, "x").err(),
    ] {
        assert!(r.as_ref().is_some_and(|m| m.contains("share the GUID")), "{r:?}");
    }
}

#[test]
fn elements_are_named_as_uied_names_them() {
    // Ids and element names of the game's layouts.
    for (id, name) in [
        ("DY_text", "dy_text"),
        ("job-indicator", "job_indicator"),
        ("3K_HUD_paragraph-TEST2", "_3k_hud_paragraph_test2"),
        ("root", "root"),
    ] {
        assert_eq!(twui::element_name(id), name);
    }
}

#[test]
fn rename_needs_a_name() {
    assert!(twui::rename(&doc(), PANEL, "").is_err());
    assert!(twui::rename(&doc(), PANEL, "  ").is_err());
    let d = twui::rename(&doc(), PANEL, " main ").expect("renamed");
    assert!(text(&d).contains("id=\"main\""), "{}", text(&d));

    // The id it has: nothing changes, whatever the element is called.
    let file = FILE.replace("<panel", "<odd").replace("</panel", "</odd");
    let d = XmlDoc::parse(file.clone().into_bytes()).expect("parses");
    assert_eq!(text(&twui::rename(&d, PANEL, "panel").expect("renamed")), file);
}

#[test]
fn problems_finds_a_component_without_its_node() {
    let d = XmlDoc::parse(FILE.replace(&format!("\t\t\t\t<label this=\"{LABEL}\"/>\r\n"), "").into_bytes()).expect("parses");
    let p = twui::problems(&d);
    assert!(p.len() == 1 && p[0].contains(LABEL), "{p:?}");
}
