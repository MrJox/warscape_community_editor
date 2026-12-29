//! The Scene panel of a map: the tools' shared tree (`wce_editor::scene_tree`) over what the map has (`outline`), and what is done to the
//! things picked, from a row's right-click menu or the viewport's. The eye and the arrow are the view's, not the map's: nothing of them is
//! saved or exported.

use wce_editor::editor::Editor;
use wce_editor::scene_tree::{self, Event, Head, Row, Rows, Switch, Tree, Type};
use wce_editor::{gui, icons, shortcuts, theme};
use wce_scene::render_scene::{DocumentId, SourceRef};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::forest::item_tree;

use crate::outline::{At, BATTLE_AREAS, KINDS, Outline, heading_key};
use crate::tool::TerrainTool;

/// Something to do to what is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// One more like the first picked is placed next.
    More,
    Duplicate,
    PutDown,
    LookAt,
    EditPoints,

    /// Battle catchment areas kept from the generator, or given to it.
    Protect(bool),

    /// Their deployment zones made again.
    Zones,

    /// A battle at one.
    Launch,
    Delete,
}

/// The panel's, between frames.
#[derive(Default)]
pub struct ScenePanel {
    pub tree: Tree,

    /// The first thing picked that the tree last followed (one picked elsewhere is opened up to and scrolled into view).
    synced: Option<u64>,

    /// The viewport's menu opens on the next frame.
    pub menu_opens: bool,
}

enum Asked {
    Do(Act),
    Rename(usize),
    SelectAll(u64),
    Show(u64, bool),
    Unlock(u64, bool),
    BattleAreas,
}

struct MapRows<'a> {
    o: &'a Outline,
    d: &'a MapDocument,
    doc: DocumentId,
    asked: Vec<Asked>,
}

impl MapRows<'_> {
    fn at(&self, i: usize) -> (At, usize) {
        self.o.at(i).unwrap_or((At::Head(0), 0))
    }
}

impl Rows for MapRows<'_> {
    fn len(&self) -> usize {
        self.o.len()
    }

    fn key(&self, i: usize) -> u64 {
        match self.at(i).0 {
            At::Head(h) => heading_key(h),
            At::Item(id) => id,
        }
    }

    fn find(&self, key: u64) -> Option<usize> {
        self.o.find(key)
    }

    fn source(&self, i: usize) -> Option<SourceRef> {
        match self.at(i).0 {
            At::Head(_) => None,
            At::Item(item) => Some(SourceRef { doc: self.doc, item }),
        }
    }

    fn row(&self, i: usize) -> Row<'_> {
        let (at, depth) = self.at(i);
        let kids = self.o.holds(self.d, at);
        let (mut label, icon, tip) = match at {
            At::Head(h) => {
                let folder = (icons::FOLDER, "Folder");
                let (icon, tip) = match self.o.head_kind(h) {
                    None => (icons::MAP, "Map"),
                    Some(k) if depth == 1 => (KINDS[k].icon, KINDS[k].name),
                    Some(_) => folder,
                };
                (self.o.head_name(h).into(), icon, tip)
            }
            At::Item(id) => {
                let kind = &KINDS[self.o.item_kind(id)];
                (self.o.label(self.d, id), kind.icon, kind.one)
            }
        };
        if kids > 0 {
            label = format!("{label}  ({kids})").into();
        }
        let key = self.key(i);
        let (shown, free) = self.o.own(key);
        let protected = matches!(at, At::Item(id) if self.d.is_protected_area(id));
        Row {
            depth,
            branch: self.o.can_open(self.d, at),
            open: self.o.is_open(self.d, i),
            kids,
            label,
            colour: None,
            mark: protected.then(|| (icons::SHIELD, theme::text())),
            note: None,
            icon,
            tip: if protected { format!("{tip}, protected: Generate leaves it as it is") } else { tip.to_owned() },
            shown: Switch { own: shown, whole: self.o.shows(key) },
            selectable: Switch { own: free, whole: !self.o.locks(key) },
        }
    }

    fn menu(&mut self, i: usize) {
        let key = self.key(i);
        match self.at(i).0 {
            At::Head(h) => {
                if gui::menu_item(&format!("{}  Select everything in it", icons::SQUARE_DASHED), None, false, true) {
                    self.asked.push(Asked::SelectAll(key));
                }
                let battle = h == 0 && !self.d.terry_frame.y_from_lf || self.o.head_kind(h) == Some(BATTLE_AREAS);
                if battle && gui::menu_item(&format!("{}  Generate battle catchment areas", icons::SWORDS), None, false, true) {
                    self.asked.push(Asked::BattleAreas);
                }
            }
            At::Item(id) => {
                let acts = menu_acts(self.d, id);
                self.asked.extend(acts.map(Asked::Do));
                let rename = shortcuts::label("terrain.rename");
                if item_tree(id).is_none() && gui::menu_item(&format!("{}  Rename", icons::PENCIL), rename.as_deref(), false, true) {
                    self.asked.push(Asked::Rename(i));
                }
            }
        }
        gui::separator();
        let (shown, free) = self.o.own(key);
        let (icon, label) = if shown { (icons::EYE_OFF, "Hide") } else { (icons::EYE, "Show") };
        if gui::menu_item(&format!("{icon}  {label}"), None, false, true) {
            self.asked.push(Asked::Show(key, !shown));
        }
        if gui::menu_item(if free { "Lock" } else { "Unlock" }, None, false, true) {
            self.asked.push(Asked::Unlock(key, !free));
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(if free { "Locks it: a click passes it by." } else { "Unlocks it: it can be selected again." });
        }
    }
}

/// The lines of the things' menu that work on what is picked.
fn menu_acts(d: &MapDocument, id: u64) -> Option<Act> {
    let (area, kept) = (d.is_battle_area(id), d.is_protected_area(id));
    let points = d.project().and_then(|p| p.polyline(p.entity(id)?)).is_some();
    let lines = [
        (Act::More, icons::PLUS, "Place more like it", None, d.terry_frame.y_from_lf),
        (Act::Duplicate, icons::COPY, "Duplicate", Some("terrain.duplicate"), true),
        (Act::PutDown, icons::ARROW_DOWN_TO_LINE, "To the ground", None, d.terry_frame.y_from_lf),
        (Act::EditPoints, icons::SPLINE, "Edit its points", None, points),
        (Act::Protect(true), icons::SHIELD, "Protect from Generate", None, area && !kept),
        (Act::Protect(false), icons::SHIELD, "Give to Generate", None, kept),
        (Act::Zones, icons::FLAG, "Make its deployment zones", None, area),
        (Act::Launch, icons::PLAY, "Launch in game here...", None, area),
        (Act::LookAt, icons::CROSSHAIR, "Look at it", None, true),
        (Act::Delete, icons::TRASH_2, "Delete", Some("terrain.delete"), true),
    ];
    let mut out = None;
    for (act, icon, label, key, there) in lines {
        let key = key.and_then(shortcuts::label);
        if there && gui::menu_item(&format!("{icon}  {label}"), key.as_deref(), false, true) {
            out = Some(act);
        }
    }
    out
}

impl TerrainTool {
    pub(crate) fn draw_scene_panel(&mut self, e: &mut Editor) {
        gui::set_next_window_size(gui::v2(380.0, 600.0), gui::COND_FIRST_USE_EVER);
        // The arrow keys are the tree's: Dear ImGui's keyboard navigation would walk them over the panel's widgets instead.
        if !gui::begin("Scene", None, gui::WINDOW_NO_NAV_INPUTS) {
            gui::end();
            return;
        }
        let doc = self.shown;
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else {
            gui::text_disabled("No map open.");
            gui::end();
            return;
        };

        // Picked elsewhere (the viewport): the tree opens down to it.
        let first = e.selection.items().first().filter(|s| s.doc == doc).map(|s| s.item);
        if first != self.scene.synced {
            self.scene.synced = first;
            if let Some(item) = first {
                self.outline.reveal(item);
                self.scene.tree.scroll_to = Some(item);
            }
        }

        let o = &mut self.outline;
        let (hidden, listed) = (o.types_hidden(), o.types());
        let types = || {
            let of = |&(k, count, shown): &(usize, usize, bool)| Type {
                key: k.to_string(),
                icon: KINDS[k].icon,
                name: KINDS[k].name.to_owned(),
                tip: KINDS[k].one.to_owned(),
                count,
                shown,
            };
            listed.iter().map(of).collect()
        };
        for (k, on) in scene_tree::filters(&mut o.filter, "Filter by name or type", hidden, types) {
            k.parse().into_iter().for_each(|k| o.show_type(k, on));
        }
        o.arrange(d);

        self.scene.tree.header(
            &[
                ("##h_type", "Type", Head::Icon(icons::BOX)),
                ("##h_eye", "Visible: click a row's to hide or show it here (the map keeps it)", Head::Eye),
                ("##h_act", "Selectable: click a row's to lock it or make it selectable", Head::Cursor),
            ],
            |_, _, _, _| {},
        );
        let mut rows = MapRows { o, d, doc, asked: vec![] };
        let mut events = vec![];
        if gui::begin_child("scenetree", gui::v2(0.0, 0.0), gui::CHILD_BORDERS, gui::WINDOW_NO_NAV_INPUTS) {
            events = self.scene.tree.draw(&mut rows, &mut e.selection);
        }
        let hovered = gui::is_window_hovered_with_children();
        gui::end_child();
        events.extend(self.scene.tree.keys(&rows, &mut e.selection));
        let one = e.selection.items().first().filter(|_| e.selection.items().len() == 1).and_then(|s| rows.find(s.item));
        if let Some(i) = one.filter(|_| hovered && !gui::io().WantTextInput && shortcuts::pressed("terrain.rename", false)) {
            rows.asked.push(Asked::Rename(i));
        }

        let mut asked = std::mem::take(&mut rows.asked);
        let keys: Vec<u64> = events
            .iter()
            .map(|ev| match ev {
                Event::DoubleClicked(i) | Event::Open(i, _) | Event::Show(i, _) | Event::Unlock(i, _) | Event::Rename(i, _) => rows.key(*i),
                _ => 0,
            })
            .collect();
        let open_now: Vec<bool> = events.iter().map(|ev| matches!(ev, Event::DoubleClicked(i) if rows.o.is_open(d, *i))).collect();
        if let Some(Asked::Rename(i)) = asked.iter().find(|a| matches!(a, Asked::Rename(_)))
            && let At::Item(id) = rows.at(*i).0
            && item_tree(id).is_none()
        {
            let name = rows.o.label(d, id).into_owned();
            self.scene.tree.begin_rename(id, name);
        }

        let mut names = vec![];
        for ((event, key), open) in events.into_iter().zip(keys).zip(open_now) {
            match event {
                Event::Picked => {
                    self.scene.synced = e.selection.items().first().filter(|s| s.doc == doc).map(|s| s.item);
                    if !e.selection.is_empty() {
                        self.stop_making(e);
                        e.pending_focus = Some("Inspector".to_owned());
                    }
                }
                // A heading opens, anything else is looked at.
                Event::DoubleClicked(_) if crate::outline::key_heading(key).is_some() => self.outline.open(key, !open),
                Event::DoubleClicked(_) => asked.push(Asked::Do(Act::LookAt)),
                Event::Open(_, on) => self.outline.open(key, on),
                Event::Show(_, on) => asked.push(Asked::Show(key, on)),
                Event::Unlock(_, on) => asked.push(Asked::Unlock(key, on)),
                Event::Rename(_, name) => names.push((key, name)),
                Event::Drop { .. } => {}
            }
        }
        gui::end();

        for (id, name) in names {
            if let Some(d) = e.docs.find_as_mut::<MapDocument>(doc) {
                d.rename_entity(id, &name);
            }
        }
        for a in asked {
            self.do_asked(e, a);
        }
    }

    fn do_asked(&mut self, e: &mut Editor, a: Asked) {
        let doc = self.shown;
        // The whole selection's switch goes with one of its rows'.
        let targets = |e: &Editor, key: u64| {
            let picked: Vec<u64> = e.selection.items().iter().filter(|s| s.doc == doc).map(|s| s.item).collect();
            if picked.contains(&key) { picked } else { vec![key] }
        };
        match a {
            Asked::Do(act) => self.do_to_selected(e, act),
            Asked::Rename(_) => {}
            Asked::SelectAll(key) => {
                let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return };
                let all = self.outline.under(d, key);
                e.status(&format!("{} selected", all.len()), false);
                e.selection.replace(all.into_iter().map(|item| SourceRef { doc, item }).collect());
                self.scene.synced = e.selection.items().first().map(|s| s.item);
            }
            Asked::Show(key, on) => {
                let keys = targets(e, key);
                if let Some(d) = e.docs.find_as::<MapDocument>(doc) {
                    self.outline.show(d, &keys, on);
                }
            }
            Asked::Unlock(key, on) => {
                let keys = targets(e, key);
                if let Some(d) = e.docs.find_as::<MapDocument>(doc) {
                    self.outline.unlock(d, &keys, on);
                }
            }
            Asked::BattleAreas => {
                self.set_page(super::Page::Export);
                e.pending_focus = Some("Terrain".to_owned());
                let said = self.plan_areas(e, super::areas::Ask::All);
                crate::armies::Armies::say(e, said);
            }
        }
    }

    /// Does something to what is picked.
    pub(crate) fn do_to_selected(&mut self, e: &mut Editor, act: Act) {
        let doc = self.shown;
        match act {
            Act::Duplicate => {
                let said = crate::picked::duplicate_selected(e, doc);
                crate::armies::Armies::say(e, said);
            }
            Act::Delete => {
                let said = crate::picked::delete_selected(e, doc);
                crate::armies::Armies::say(e, said);
            }
            Act::Protect(on) => {
                let ids: Vec<u64> = e.selection.items().iter().filter(|s| s.doc == doc).map(|s| s.item).collect();
                let said = super::areas::protect(e, doc, &ids, on);
                crate::armies::Armies::say(e, said);
            }
            Act::Zones => {
                let ids: Vec<u64> = e.selection.items().iter().filter(|s| s.doc == doc).map(|s| s.item).collect();
                let said = super::areas::zones(e, doc, &ids);
                crate::armies::Armies::say(e, said);
            }
            Act::Launch => self.launch_clicked(e, None),
            Act::PutDown => self.put_down = true,
            Act::LookAt => self.look_at = e.selection.items().iter().find(|s| s.doc == doc).map(|s| s.item),
            Act::EditPoints => {
                self.stop_making(e);
                self.terry.mode = crate::terry_view::Mode::EditPoints;
                e.status("drag a point where it goes; Shift + click a side adds one, Ctrl + click a point removes it; Esc stops", false);
            }
            Act::More => self.place_more(e),
        }
    }

    /// The menu of what is picked, at the mouse.
    pub(crate) fn draw_selection_menu(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.scene.menu_opens) {
            gui::open_popup("scene_context");
        }
        if !gui::begin_popup("scene_context") {
            return;
        }
        let mut act = None;
        let mut adds = false;
        let first = e.selection.items().iter().find(|s| s.doc == self.shown).map(|s| s.item);
        if let (Some(id), Some(d)) = (first, e.docs.find_as::<MapDocument>(self.shown)) {
            let name = wce_editor_core::document::Document::describe(d, SourceRef { doc: self.shown, item: id });
            let n = e.selection.items().len();
            gui::text_disabled(&if n == 1 { name } else { format!("{n} selected") });
            act = menu_acts(d, id);
            gui::separator();
        }
        let key = shortcuts::label("terrain.quick_add");
        if gui::menu_item(&format!("{}  Add here...", icons::PLUS), key.as_deref(), false, true) {
            adds = true;
        }
        gui::end_popup();
        if adds {
            self.create.list.request_quick_add();
        }
        if let Some(act) = act {
            self.do_to_selected(e, act);
        }
    }
}
