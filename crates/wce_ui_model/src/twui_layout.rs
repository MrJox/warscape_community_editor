//! Where a `.twui.xml` layout's components and pictures go on screen, as the draw list the canvas paints (`DrawItem`): the layouts as
//! they load, with their templates and the data a preview can build (`crate::cco`), no scripts or simulation.
//!
//! Three Kingdoms' versions (129, 135, 136) follow the game's own rules (from the game's executable, 1.7.2.0): a component sits at its
//! parent + `offset` (UIEd saved the docked position there) and only re-docks, to trunc(dock cell) plus `dock_offset`, when its parent is
//! drawn at another size than its own design size or it is a top-level component; a missing state or image size is 32; images sit at the
//! state + their `offset` and resize and re-dock with their state. Other versions use an approximation (docking + anchor + offset against
//! the parent).

use std::collections::HashMap;
use std::rc::Rc;

use wce_formats::xml_doc::{XmlDoc, decode_entities};

use crate::cco::{Callback, Scope};
use crate::draw::{DrawItem, DrawKind, normalize_image_path};
use crate::twui::{MAX_DEPTH, TwuiIndex};
use crate::twui_rules::{
    EngineImage, ListParams, ResizeFlags, child_resize, dock_info, leading_number, list_layout, parse_colour, radial_layout, redock_offset,
    resize_state_images,
};

/// The layout versions the game's own rules are known for.
pub const ENGINE_VERSIONS: [u32; 3] = [129, 135, 136];

/// A missing state or image width or height, as the game reads it.
const ENGINE_DEFAULT_SIZE: f32 = 32.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A font category of `ui/fontcategories.xml` (its first threshold).
#[derive(Clone, Debug, PartialEq)]
pub struct FontCat {
    pub font: String,
    pub size: f32,
    pub leading: Option<f32>,
    pub colour: Option<String>,
}

pub type FontCats = HashMap<String, FontCat>;

/// The categories of a `fontcategories.xml` text.
pub fn parse_font_categories(xml: &[u8]) -> FontCats {
    let mut out = FontCats::new();
    let Ok(d) = XmlDoc::parse(xml.to_vec()) else { return out };
    let els = d.elements();
    for (i, el) in els.iter().enumerate() {
        if el.name != "font" {
            continue;
        }

        let Some(name) = d.get(i, "name") else { continue };
        let threshold = els[i]
            .children
            .iter()
            .flat_map(|&c| std::iter::once(c).chain(els[c].children.iter().copied()))
            .find(|&c| els[c].name == "threshold");
        let Some(t) = threshold else { continue };
        let (Some(font), Some(size)) = (d.get(t, "font_name"), d.get(t, "size").and_then(|s| s.trim().parse().ok())) else { continue };
        out.insert(
            name,
            FontCat { font, size, leading: d.get(i, "leading").and_then(|s| s.trim().parse().ok()), colour: d.get(i, "colour") },
        );
    }

    out
}

/// What the layout pass gives the canvas.
#[derive(Clone, Debug, Default)]
pub struct TwuiDraw {
    /// In paint order. `DrawItem::entry` indexes `guids`.
    pub items: Vec<DrawItem>,

    /// The components drawn, in hierarchy order: index -> GUID. What a ComponentCreator's layout draws has the GUID of the component that
    /// embeds it: the open layout has no other for it.
    pub guids: Vec<String>,

    /// Each drawn component's rectangle (same index as `guids`), for picking and outlines.
    pub rects: Vec<Rect>,

    /// The screen: the root's state size (its design resolution) or the size asked for.
    pub canvas: Rect,
}

// ---- reading attributes

#[derive(Clone, Copy)]
struct Doc<'a> {
    d: &'a XmlDoc,
}

impl Doc<'_> {
    fn get(&self, e: usize, k: &str) -> Option<String> {
        self.d.get(e, k)
    }

    fn num(&self, e: Option<usize>, k: &str, fallback: f32) -> f32 {
        e.and_then(|e| self.get(e, k)).and_then(|v| leading_number(&v)).unwrap_or(fallback)
    }

    fn num_opt(&self, e: usize, k: &str) -> Option<f32> {
        self.get(e, k).and_then(|v| leading_number(&v))
    }

    fn vec2(&self, e: usize, k: &str, fallback: (f32, f32)) -> (f32, f32) {
        let Some(s) = self.get(e, k) else { return fallback };
        let mut parts = s.split(',');
        let x = parts.next().and_then(leading_number).unwrap_or(fallback.0);
        let y = parts.next().and_then(leading_number).unwrap_or(fallback.1);
        (x, y)
    }

    fn child(&self, e: usize, tag: &str) -> Option<usize> {
        self.d.elements()[e].children.iter().copied().find(|&c| self.d.elements()[c].name == tag)
    }

    fn children(&self, e: usize) -> &[usize] {
        &self.d.elements()[e].children
    }

    fn name(&self, e: usize) -> &str {
        &self.d.elements()[e].name
    }

    fn states(&self, comp: usize) -> Vec<usize> {
        self.child(comp, "states").map(|s| self.children(s).to_vec()).unwrap_or_default()
    }

    /// The state drawn: `currentstate`, else `defaultstate`, else the first.
    fn active_state(&self, comp: usize) -> Option<usize> {
        let states = self.states(comp);
        let cur = self.get(comp, "currentstate").or_else(|| self.get(comp, "defaultstate"));
        cur.and_then(|g| states.iter().copied().find(|&s| crate::twui::guid_of(self.d, s).as_deref() == Some(g.as_str())))
            .or(states.first().copied())
    }

    fn is_templated(&self, comp: usize) -> bool {
        self.get(comp, "part_of_template").as_deref() == Some("true")
            || (self.get(comp, "template_id").is_some_and(|t| !t.is_empty()) && self.child(comp, "state_uniqueguids").is_some())
    }

    fn hidden(&self, e: Option<usize>) -> bool {
        e.is_some_and(|e| self.get(e, "visible").as_deref() == Some("false") || self.get(e, "is_visible").as_deref() == Some("false"))
    }
}

// ---- the pass

/// Reads a layout of the packs by its path (`ui/templates/<id>.twui.xml`, a ComponentCreator's `<layout>.twui.xml`), None when there is
/// no such file.
pub type TemplateLoader<'a> = dyn Fn(&str) -> Option<Rc<XmlDoc>> + 'a;

/// A template component: its layout and the element.
type TplComp = (Rc<XmlDoc>, usize);

struct Pass<'a> {
    /// The layout being walked: the one asked for, or a layout a ComponentCreator embeds.
    cur: Rc<XmlDoc>,
    ix: TwuiIndex,
    engine: bool,
    cats: &'a FontCats,
    load: &'a TemplateLoader<'a>,
    loc: &'a HashMap<String, String>,
    context: Option<&'a UiContext>,
    /// The scope each component's subtree is evaluated in, by (layout, hierarchy element); the root's for one not listed.
    scopes: HashMap<(usize, usize), Scope>,
    /// Lists (`List` / `ContextList` with one child) draw that child once, a preview of an empty list; else nothing,
    /// as the game without data.
    preview_lists: bool,
    /// The ComponentCreator layouts the walk is in, by path: one that embeds itself, by others too, is not entered again.
    embedding: Vec<String>,
    /// How many components deep the walk is, through all of them.
    level: usize,
    /// The component of the layout asked for whose ComponentCreator is being drawn.
    embedded_by: Option<String>,
    templates: HashMap<String, Option<Rc<XmlDoc>>>,
    /// A `part_of_template` component (by GUID) -> its counterpart in its templated ancestor's template.
    parts: HashMap<String, TplComp>,
    out: TwuiDraw,
}

/// What the layout pass reads besides the layout.
pub struct LayoutInputs<'a> {
    /// The game's font categories.
    pub cats: &'a FontCats,

    /// The screen (None: the root's own size).
    pub screen: Option<(f32, f32)>,

    /// The layouts it uses: templates, the layouts ComponentCreators embed.
    pub load: &'a TemplateLoader<'a>,

    /// Each list draws its row once (else nothing, as the game without data).
    pub preview_lists: bool,

    /// The game's loc strings: localised state text and `{{tr:}}` replacements.
    pub loc: &'a HashMap<String, String>,

    /// The player the layout is drawn for (the DB's factions, the court's titles): the layouts' contexts are evaluated against it.
    /// None: nothing but the static layout.
    pub context: Option<&'a UiContext>,
}

/// The data the layouts' contexts are evaluated against.
#[derive(Clone, Debug, Default)]
pub struct UiContext {
    pub db: Rc<crate::ui_db::UiDb>,
    pub perspective: crate::ui_db::Perspective,
    /// The root scope (`PlayersFaction`, the panel's script data).
    pub root: Scope,

    /// The data packs the panel's scripts publish, by script id (`ContextInitScriptObject`'s `script_id`).
    pub packs: HashMap<String, crate::cco::Val>,
}

/// The script ids a layout's components declare (`ContextInitScriptObject` `script_id`), in hierarchy order: the first is the page's.
pub fn script_ids(d: &XmlDoc) -> Vec<String> {
    let x = Doc { d };
    let mut out: Vec<String> = vec![];
    for (i, el) in d.elements().iter().enumerate() {
        if el.name != "callback_with_context" || x.get(i, "callback_id").as_deref() != Some("ContextInitScriptObject") {
            continue;
        }

        let Some(props) = x.child(i, "child_m_user_properties") else { continue };
        for &q in x.children(props) {
            if x.get(q, "name").as_deref() == Some("script_id")
                && let Some(v) = x.get(q, "value").filter(|v| !v.is_empty())
                && !out.contains(&v)
            {
                out.push(v);
            }
        }
    }

    out
}

/// The layout as it loads, drawn with what `inputs` holds.
pub fn layout_with(d: &XmlDoc, inputs: &LayoutInputs) -> TwuiDraw {
    let LayoutInputs { cats, screen, load, preview_lists, loc, context } = *inputs;
    let ix = TwuiIndex::of(d);
    let engine = ix.version(d).is_some_and(|v| ENGINE_VERSIONS.contains(&v));
    let mut p = Pass {
        cur: Rc::new(d.clone()),
        ix,
        engine,
        cats,
        load,
        loc,
        context,
        scopes: HashMap::new(),
        preview_lists,
        embedding: vec![],
        level: 0,
        embedded_by: None,
        templates: HashMap::new(),
        parts: HashMap::new(),
        out: TwuiDraw::default(),
    };
    let Some(root) = p.ix.root(d) else { return p.out };
    p.map_parts(root, None, 0);
    let root_guid = d.get(root, "this").unwrap_or_default();
    let root_comp = p.ix.comps.get(&root_guid).copied();
    let root_state = root_comp.and_then(|c| p.x().active_state(c));
    let design = (p.x().num(root_state, "width", 1920.0), p.x().num(root_state, "height", 1080.0));
    let canvas = Rect { x: 0.0, y: 0.0, w: screen.map_or(design.0, |s| s.0), h: screen.map_or(design.1, |s| s.1) };
    p.out.canvas = canvas;
    if let Some(rc) = root_comp {
        p.push(root, rc, root_state, canvas);
        p.recurse(root, root, canvas, design);
    }

    p.out
}

impl Pass<'_> {
    fn x(&self) -> Doc<'_> {
        Doc { d: &self.cur }
    }

    fn template(&mut self, id: &str) -> Option<Rc<XmlDoc>> {
        if !self.templates.contains_key(id) {
            let t = (self.load)(&format!("ui/templates/{id}.twui.xml"));
            self.templates.insert(id.to_owned(), t);
        }

        self.templates[id].clone()
    }

    /// The component of a template layout an instance of it draws: the one whose id is the template's, else the first that is not the root.
    fn template_component(t: &XmlDoc, id: &str) -> Option<usize> {
        let ix = TwuiIndex::of(t);
        let comps = &t.elements()[ix.components?].children;
        comps
            .iter()
            .copied()
            .find(|&c| t.get(c, "id").as_deref() == Some(id))
            .or_else(|| comps.iter().copied().find(|&c| t.get(c, "id").as_deref() != Some("root")))
    }

    /// Maps each `part_of_template` component to the component of the same id in its nearest templated ancestor's template.
    fn map_parts(&mut self, node: usize, ids: Option<&(Rc<XmlDoc>, HashMap<String, usize>)>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }

        let cur = self.cur.clone();
        let x = Doc { d: &cur };
        let comp = x.get(node, "this").and_then(|g| self.ix.comps.get(&g).copied());
        let mut own: Option<(Rc<XmlDoc>, HashMap<String, usize>)> = None;
        if let Some(c) = comp {
            if let Some(t) = x.get(c, "template_id").filter(|t| !t.is_empty()).and_then(|t| self.template(&t)) {
                let mut m = HashMap::new();
                let tix = TwuiIndex::of(&t);
                if let Some(cs) = tix.components {
                    for &k in &t.elements()[cs].children {
                        if let Some(id) = t.get(k, "id") {
                            m.entry(id).or_insert(k);
                        }
                    }
                }

                own = Some((t, m));
            } else if let Some((t, m)) = ids
                && x.get(c, "part_of_template").as_deref() == Some("true")
                && let Some(&k) = x.get(c, "id").and_then(|id| m.get(&id))
                && let Some(g) = crate::twui::guid_of(x.d, c)
            {
                self.parts.insert(g, (t.clone(), k));
            }
        }

        let next = own.as_ref().or(ids).cloned();
        for child in x.children(node).to_vec() {
            self.map_parts(child, next.as_ref(), depth + 1);
        }
    }

    /// The template component a templated instance draws: its own template's, else the counterpart of a template part.
    fn template_for(&mut self, comp: usize) -> Option<TplComp> {
        let cur = self.cur.clone();
        let x = Doc { d: &cur };
        if let Some(id) = x.get(comp, "template_id").filter(|t| !t.is_empty())
            && let Some(t) = self.template(&id)
            && let Some(c) = Self::template_component(&t, &id)
        {
            return Some((t, c));
        }

        crate::twui::guid_of(x.d, comp).and_then(|g| self.parts.get(&g).cloned())
    }

    /// A component's size: templated -> `dimensions`; else its state's (32 for a missing one in the game's rules, else the parent's).
    fn size_for(&self, comp: usize, state: Option<usize>, parent: Rect) -> (f32, f32) {
        if self.x().is_templated(comp) {
            return self.x().vec2(comp, "dimensions", (0.0, 0.0));
        }

        if self.engine {
            (self.x().num(state, "width", ENGINE_DEFAULT_SIZE), self.x().num(state, "height", ENGINE_DEFAULT_SIZE))
        } else {
            (self.x().num(state, "width", parent.w), self.x().num(state, "height", parent.h))
        }
    }

    fn resolve_size(&self, comp: usize, design_child: (f32, f32), parent: Rect, parent_design: (f32, f32)) -> (f32, f32) {
        if self.x().is_templated(comp) {
            return design_child;
        }

        let flag = |k: &str| self.x().get(comp, k).as_deref() != Some("false");
        let on = |k: &str| self.x().get(comp, k).as_deref() == Some("true");
        if self.engine {
            let f = ResizeFlags {
                horizontal: flag("allowhorizontalresize"),
                vertical: flag("allowverticalresize"),
                relative: on("isrelativeresize"),
                aspect_locked: on("isaspectratiolocked"),
            };
            return child_resize(design_child, &f, parent_design, (parent.w, parent.h));
        }

        let (dw, dh) = (parent.w - parent_design.0, parent.h - parent_design.1);
        (
            if flag("allowhorizontalresize") { design_child.0 + dw } else { design_child.0 },
            if flag("allowverticalresize") { design_child.1 + dh } else { design_child.1 },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn position(
        &self,
        parent: Rect,
        parent_design: (f32, f32),
        comp: usize,
        w: f32,
        h: f32,
        design_child: (f32, f32),
        attach: bool,
    ) -> Rect {
        let docking = self.x().get(comp, "docking");
        let dock_point = self.x().get(comp, "dock_point");
        let offset_attr = self.x().get(comp, "offset");
        let (ox, oy) = self.x().vec2(comp, "offset", (0.0, 0.0));
        if docking.is_none()
            && let Some(dp) = dock_point.as_deref()
        {
            let (hf, vf, ext) = dock_info(Some(dp));
            let def = (if ext == Some('h') { 1.0 - hf } else { hf }, if ext == Some('v') { 1.0 - vf } else { vf });
            let (ax, ay) = self.x().vec2(comp, "component_anchor_point", def);
            return Rect { x: parent.x + hf * parent.w - ax * w + ox, y: parent.y + vf * parent.h - ay * h + oy, w, h };
        }

        if self.engine {
            let dock_offset = self.x().vec2(comp, "dock_offset", (0.0, 0.0));
            if attach && docking.as_deref().is_some_and(|d| d != "None") {
                let (dx, dy) = redock_offset(docking.as_deref(), (ox, oy), dock_offset, (parent.w, parent.h), (w, h));
                return Rect { x: parent.x + dx, y: parent.y + dy, w, h };
            }

            if (parent.w, parent.h) == parent_design && (w, h) == design_child {
                return Rect { x: parent.x + ox, y: parent.y + oy, w, h };
            }

            let (dx, dy) = redock_offset(docking.as_deref(), (ox, oy), dock_offset, (parent.w, parent.h), (w, h));
            return Rect { x: parent.x + dx, y: parent.y + dy, w, h };
        }

        let (hf, vf, ext) = dock_info(docking.as_deref());
        let def = (if ext == Some('h') { 1.0 - hf } else { hf }, if ext == Some('v') { 1.0 - vf } else { vf });
        let (ax, ay) = self.x().vec2(comp, "component_anchor_point", def);
        if offset_attr.is_some() {
            let dox = ox - (hf * parent_design.0 - ax * design_child.0);
            let doy = oy - (vf * parent_design.1 - ay * design_child.1);
            return Rect { x: parent.x + hf * parent.w - ax * w + dox, y: parent.y + vf * parent.h - ay * h + doy, w, h };
        }

        Rect { x: parent.x + hf * parent.w - ax * w, y: parent.y + vf * parent.h - ay * h, w, h }
    }

    /// The visible children of a hierarchy node, with their component and state.
    fn visible_children(&mut self, node: usize) -> Vec<(usize, usize, Option<usize>)> {
        let mut out = vec![];
        let parent = self.scope_of(node);
        for child in self.x().children(node).to_vec() {
            let Some(g) = self.x().get(child, "this") else { continue };
            let Some(&comp) = self.ix.comps.get(&g) else { continue };
            let scope = self.enter(child, comp, &parent);
            let state = self.state_for(comp, &scope);
            if !self.shown(comp, state, &scope) {
                continue;
            }

            out.push((child, comp, state));
        }

        out
    }

    fn key(&self, node: usize) -> (usize, usize) {
        (Rc::as_ptr(&self.cur) as usize, node)
    }

    /// The scope a component's own callbacks and its subtree are evaluated in.
    fn scope_of(&self, node: usize) -> Scope {
        self.scopes.get(&self.key(node)).cloned().or_else(|| self.context.map(|c| c.root.clone())).unwrap_or_default()
    }

    /// A component entered from its parent's scope: its ContextPropagators applied; remembered for its subtree.
    fn enter(&mut self, node: usize, comp: usize, parent: &Scope) -> Scope {
        let cbs = self.callbacks_of(comp);
        let mut scope = crate::cco::propagate(&cbs, self.x().get(comp, "id").as_deref(), parent);
        if let Some(ctx) = self.context
            && let Some(pack) = cbs
                .iter()
                .filter(|c| c.id == "ContextInitScriptObject")
                .flat_map(|c| c.properties.iter())
                .find(|(n, _)| n == "script_id")
                .and_then(|(_, id)| ctx.packs.get(id))
        {
            scope.data_pack = Some(pack.clone());
        }

        let key = self.key(node);
        self.scopes.insert(key, scope.clone());
        scope
    }

    /// The state drawn: the one a ContextStateSetterConditional picks, else the authored current one.
    fn state_for(&self, comp: usize, scope: &Scope) -> Option<usize> {
        let x = self.x();
        if self.context.is_some()
            && let Some(name) = crate::cco::conditional_state_name(&self.callbacks_of(comp), scope)
            && let Some(st) = x.states(comp).into_iter().find(|&s| x.get(s, "name").as_deref() == Some(name.as_str()))
        {
            return Some(st);
        }

        x.active_state(comp)
    }

    /// Whether a component is drawn: what its visibility setters decide, else its static flag.
    fn shown(&self, comp: usize, state: Option<usize>, scope: &Scope) -> bool {
        let x = self.x();
        if self.context.is_some()
            && let Some(v) = crate::cco::script_visibility(&self.callbacks_of(comp), x.get(comp, "id").as_deref(), scope)
        {
            return v;
        }

        !(x.hidden(Some(comp)) || x.hidden(state))
    }

    /// A component's callbacks, their expressions and properties decoded.
    fn callbacks_of(&self, comp: usize) -> Vec<Callback> {
        let x = self.x();
        let dec = |v: String| String::from_utf8_lossy(&decode_entities(v.as_bytes())).into_owned();
        self.callbacks(comp)
            .into_iter()
            .map(|c| Callback {
                id: x.get(c, "callback_id").unwrap_or_default(),
                object_id: x.get(c, "context_object_id"),
                func: x.get(c, "context_function_id").map(dec),
                properties: x
                    .child(c, "child_m_user_properties")
                    .map(|p| {
                        x.children(p)
                            .iter()
                            .filter_map(|&q| Some((x.get(q, "name")?, dec(x.get(q, "value").unwrap_or_default()))))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// What is under a component; nothing deeper than [`MAX_DEPTH`].
    fn recurse(&mut self, root: usize, node: usize, parent: Rect, parent_design: (f32, f32)) {
        if self.level < MAX_DEPTH {
            self.level += 1;
            self.children_of(root, node, parent, parent_design);
            self.level -= 1;
        }
    }

    fn children_of(&mut self, root: usize, node: usize, parent: Rect, parent_design: (f32, f32)) {
        let comp = self.x().get(node, "this").and_then(|g| self.ix.comps.get(&g).copied());
        let le = comp.and_then(|c| self.x().child(c, "LayoutEngine"));

        // ComponentCreator: the box holds another layout; its top-level components draw at the box's corner.
        if let Some(path) = comp
            .and_then(|c| self.callback_property(c, "ComponentCreator", "layout"))
            .map(|p| format!("{}.twui.xml", p.replace('\\', "/").to_lowercase()))
            && self.embedding.len() < 8
            && !self.embedding.contains(&path)
            && let Some(sub) = (self.load)(&path)
        {
            let box_scope = self.scope_of(node);
            if self.embedding.is_empty() {
                self.embedded_by = self.x().get(node, "this");
            }

            let (saved, saved_ix) = (std::mem::replace(&mut self.cur, sub.clone()), std::mem::replace(&mut self.ix, TwuiIndex::of(&sub)));
            self.embedding.push(path);
            if let Some(sroot) = self.ix.root(&sub) {
                let key = self.key(sroot);
                self.scopes.insert(key, box_scope);
                self.map_parts(sroot, None, 0);
                for (w, wc, ws) in self.visible_children(sroot) {
                    let (ww, wh) = self.size_for(wc, ws, parent);
                    let rect = Rect { x: parent.x, y: parent.y, w: ww, h: wh };
                    self.push(w, wc, ws, rect);
                    self.recurse(sroot, w, rect, (ww, wh));
                }
            }

            self.embedding.pop();
            if self.embedding.is_empty() {
                self.embedded_by = None;
            }

            self.cur = saved;
            self.ix = saved_ix;
            return;
        }

        // A list (`List` / `ContextList` and one child): the game repeats the child per data row. Without data: nothing, or (previewing)
        // the child once, whatever its own visibility (list prototypes are usually hidden).
        if let Some(c) = comp
            && self.has_callback(c, &["List", "ContextList"])
            && self.x().children(node).len() == 1
        {
            if !self.preview_lists {
                return;
            }

            let parent_scope = self.scope_of(node);
            if self.context.is_some() {
                let rows = list_entries(&self.callbacks_of(c), &parent_scope);
                if !rows.is_empty() {
                    self.list_rows(root, node, le, &rows, &parent_scope, parent);
                    return;
                }

                // No rows: a list the data decides is empty (or the court's CharacterList without an assigned character) draws none;
                // one with no data to read previews its row.
                if parent_scope.data_pack.is_some()
                    || self.callbacks_of(c).iter().any(|cb| cb.func.as_deref().is_some_and(|f| f.trim() == "CharacterList"))
                {
                    return;
                }
            }

            let child = self.x().children(node)[0];
            let Some(cc) = self.x().get(child, "this").and_then(|g| self.ix.comps.get(&g).copied()) else { return };
            let row_scope = self.enter(child, cc, &parent_scope);
            let state = self.state_for(cc, &row_scope);
            let one = [(child, cc, state)];
            let placed = match le {
                Some(le) => self.layout_engine(le, &one, parent),
                None => {
                    let (w, h) = self.size_for(cc, state, parent);
                    vec![(child, cc, state, Rect { x: parent.x, y: parent.y, w, h })]
                }
            };

            for (n, c2, s2, rect) in placed {
                self.push(n, c2, s2, rect);
                self.recurse(root, n, rect, (rect.w, rect.h));
            }

            return;
        }

        let visible = self.visible_children(node);
        if let Some(le) = le
            && !visible.is_empty()
        {
            for (child, cc, state, rect) in self.layout_engine(le, &visible, parent) {
                self.push(child, cc, state, rect);
                self.recurse(root, child, rect, (rect.w, rect.h));
            }

            return;
        }

        let design_rect = Rect { x: 0.0, y: 0.0, w: parent_design.0, h: parent_design.1 };
        for (child, cc, state) in visible {
            let design_child = self.size_for(cc, state, design_rect);
            let (w, h) = self.resolve_size(cc, design_child, parent, parent_design);
            let rect = self.position(parent, parent_design, cc, w, h, design_child, node == root);
            self.push(child, cc, state, rect);
            self.recurse(root, child, rect, design_child);
        }
    }

    /// A list's rows: its child once per row, each walked with the row as its entry.
    fn list_rows(&mut self, root: usize, node: usize, le: Option<usize>, rows: &[crate::cco::Entry], parent_scope: &Scope, parent: Rect) {
        let child = self.x().children(node)[0];
        let Some(cc) = self.x().get(child, "this").and_then(|g| self.ix.comps.get(&g).copied()) else { return };
        let row_scope =
            |e: &crate::cco::Entry| Scope { entry: Some(e.value.clone()), entry_key: Some(e.key.clone()), ..parent_scope.clone() };
        let state = self.x().active_state(cc);
        let instances: Vec<(usize, usize, Option<usize>)> = rows.iter().map(|_| (child, cc, state)).collect();
        let placed = match le {
            Some(le) => self.layout_engine(le, &instances, parent),
            None => {
                let mut y = parent.y;
                let mut out = vec![];
                for _ in rows {
                    let (w, h) = self.size_for(cc, state, parent);
                    out.push((child, cc, state, Rect { x: parent.x, y, w, h }));
                    y += h;
                }

                out
            }
        };

        // `reverse_order`: the first row stands in the last place.
        let mut places: Vec<Rect> = placed.into_iter().map(|(_, _, _, rect)| rect).collect();
        if le.is_some_and(|le| self.x().get(le, "reverse_order").as_deref() == Some("true")) {
            places.reverse();
        }

        // One row at a time: the row's scope is the child's while its subtree is walked.
        for (rect, e) in places.into_iter().zip(rows) {
            // A row is drawn whatever its prototype's own visibility (prototypes are hidden).
            let s = self.enter(child, cc, &row_scope(e));
            let st = self.state_for(cc, &s);
            self.push(child, cc, st, rect);
            self.recurse(root, child, rect, (rect.w, rect.h));
        }
    }

    /// The callbacks of a component (both containers).
    fn callbacks(&self, comp: usize) -> Vec<usize> {
        let x = self.x();
        ["callbackwithcontextlist", "callbacks_with_context"]
            .iter()
            .filter_map(|t| x.child(comp, t))
            .flat_map(|l| x.children(l).to_vec())
            .filter(|&c| x.name(c) == "callback_with_context")
            .collect()
    }

    fn has_callback(&self, comp: usize, ids: &[&str]) -> bool {
        self.callbacks(comp).iter().any(|&c| self.x().get(c, "callback_id").is_some_and(|id| ids.contains(&id.as_str())))
    }

    /// A property (`child_m_user_properties`) of a component's callback.
    fn callback_property(&self, comp: usize, callback: &str, name: &str) -> Option<String> {
        let x = self.x();
        self.callbacks(comp).into_iter().filter(|&c| x.get(c, "callback_id").as_deref() == Some(callback)).find_map(|c| {
            let props = x.child(c, "child_m_user_properties")?;
            x.children(props)
                .iter()
                .copied()
                .find(|&p| x.get(p, "name").as_deref() == Some(name))
                .and_then(|p| x.get(p, "value"))
                .filter(|v| !v.is_empty())
        })
    }

    /// A `<LayoutEngine>`'s placement of its visible children.
    fn layout_engine(
        &self,
        le: usize,
        children: &[(usize, usize, Option<usize>)],
        parent: Rect,
    ) -> Vec<(usize, usize, Option<usize>, Rect)> {
        let x = self.x();
        let kind = x.get(le, "type").unwrap_or_else(|| "List".to_owned());
        let (sx, sy) = x.vec2(le, "spacing", (0.0, 0.0));
        let (mx, my) = x.vec2(le, "margins", (0.0, 0.0));
        let horizontal = kind == "HorizontalList";
        let mut ordered = children.to_vec();
        if x.get(le, "reverse_order").as_deref() == Some("true") {
            ordered.reverse();
        }

        let sizes: Vec<(f32, f32)> = ordered.iter().map(|&(_, c, s)| self.size_for(c, s, parent)).collect();
        if self.engine && (kind == "List" || horizontal) {
            let int = |k: &str, d: i32| x.get(le, k).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(d);
            let items: Vec<(f32, f32, (f32, f32))> =
                ordered.iter().zip(&sizes).map(|(&(_, c, _), &(w, h))| (w, h, x.vec2(c, "dock_offset", (0.0, 0.0)))).collect();
            let p = ListParams {
                horizontal,
                spacing: (sx, sy),
                margins: (mx, my),
                secondary_margins: x.vec2(le, "secondary_margins", (0.0, 0.0)),
                items_per_row: match int("itemsperrow", 1) {
                    0 => 1,
                    n => n,
                },
                cross_align: if horizontal { x.get(le, "vertical_alignment") } else { x.get(le, "horizontal_alignment") },
                skew_angle: int("skew_angle", 0),
            };
            let offsets = list_layout(&items, (parent.w, parent.h), &p);
            return ordered
                .iter()
                .zip(offsets)
                .zip(&sizes)
                .map(|((&(n, c, s), (ox, oy)), &(w, h))| (n, c, s, Rect { x: parent.x + ox, y: parent.y + oy, w, h }))
                .collect();
        }

        if kind == "RadialList" {
            let (radius, start) = (x.num(Some(le), "radius", 0.0), x.num(Some(le), "starting_angle", 0.0));
            let clockwise = x.get(le, "clockwise").as_deref() == Some("true");
            let (cx0, cy0) = (parent.x + parent.w / 2.0, parent.y + parent.h / 2.0);
            return ordered
                .iter()
                .zip(&sizes)
                .zip(radial_layout(ordered.len(), radius, start, sx, clockwise))
                .map(|((&(n, c, s), &(w, h)), (ox, oy))| (n, c, s, Rect { x: cx0 + ox - w / 2.0, y: cy0 + oy - h / 2.0, w, h }))
                .collect();
        }

        // A single line (the approximation for other versions).
        let (halign, valign) = (x.get(le, "horizontal_alignment"), x.get(le, "vertical_alignment"));
        let (mut cx, mut cy) = (parent.x + mx, parent.y + my);
        let mut out = vec![];
        for (&(n, c, s), &(w, h)) in ordered.iter().zip(&sizes) {
            let (px, py) = if horizontal {
                (cx, if valign.as_deref() == Some("Center") { parent.y + (parent.h - h) / 2.0 } else { cy })
            } else {
                (if halign.as_deref() == Some("Center") { parent.x + (parent.w - w) / 2.0 } else { cx }, cy)
            };
            out.push((n, c, s, Rect { x: px, y: py, w, h }));
            if horizontal {
                cx += if w != 0.0 { w + sx } else { 0.0 };
            } else {
                cy += if h != 0.0 { h + sy } else { 0.0 };
            }
        }

        out
    }

    /// A component's pictures and text into the draw list. A templated one draws its template's pictures (its `override_images` in place
    /// of the template's by slot) and takes its text attributes from the template's state of its own state's name.
    fn push(&mut self, node: usize, comp: usize, state: Option<usize>, rect: Rect) {
        let entry = self.out.guids.len();
        self.out.guids.push(self.embedded_by.clone().or_else(|| self.x().get(node, "this")).unwrap_or_default());
        self.out.rects.push(rect);
        let cur = self.cur.clone();
        let x = Doc { d: &cur };
        if x.is_templated(comp) {
            let Some((t, tc)) = self.template_for(comp) else { return };
            let td = Doc { d: &t };
            let Some(tstate) = Self::template_state(&x, comp, &td, tc) else { return };
            let overrides = overrides_of(&x, comp);
            self.images(entry, td, tc, tstate, rect, &overrides, true);
            // The text is the instance's (its own states), the attributes the template's unless the instance has its own.
            let text = state.and_then(|s| self.state_text(&x, s));
            let own_attrs = state.filter(|&s| {
                ["texthalign", "textvalign", "font_m_size", "fontcat_name", "font_m_font_name"].iter().any(|k| x.get(s, k).is_some())
            });
            match own_attrs {
                Some(s) => self.text(entry, x, s, text, rect),
                None => self.text(entry, td, tstate, text, rect),
            }

            return;
        }

        let Some(state) = state else { return };
        let scope = self.scope_of(node);
        let cbs = if self.context.is_some() { self.callbacks_of(comp) } else { vec![] };

        // ContextImageSetters: the image of their slot (`image_index`, 0 by default) replaced by what they resolve to.
        let slots = x.child(comp, "componentimages").map_or(0, |c| x.children(c).len());
        let mut overrides = vec![String::new(); slots];
        for cb in cbs.iter().filter(|c| c.id == "ContextImageSetter") {
            if let Some(path) =
                cb.func.as_deref().and_then(|f| crate::cco::eval_image_setter(f, &scope.for_object(cb.object_id.as_deref())))
            {
                let slot =
                    cb.properties.iter().find(|(n, _)| n == "image_index").and_then(|(_, v)| v.trim().parse::<usize>().ok()).unwrap_or(0);
                if let Some(over) = overrides.get_mut(slot) {
                    *over = path;
                }
            }
        }

        self.images(entry, x, comp, state, rect, &overrides, false);
        let text = self.label_text(&cbs, &scope).or_else(|| self.state_raw_text(&x, state)).map(|t| self.finish_text(&t, &scope));
        self.text(entry, x, state, text, rect);
    }

    /// What a ContextTextLabel shows: its expression in the component's scope; a court office's `Name` is the office's title for the
    /// perspective.
    fn label_text(&self, cbs: &[Callback], scope: &Scope) -> Option<String> {
        let ctx = self.context?;
        let cb = cbs.iter().find(|c| c.id == "ContextTextLabel")?;
        let f = cb.func.as_deref()?;
        let mut s = scope.for_object(cb.object_id.as_deref());
        let scope = &s.clone();
        let effect_row = scope.entry.as_ref().and_then(|e| e.get("__effect")) == Some(&crate::cco::Val::Bool(true));
        if let Some(props) = cb.object_id.as_deref().and_then(crate::effects::record_loc).filter(|_| !effect_row) {
            // A DB record's text: `<prefix><record key>` for each property its type has, the key the row's `bundle_key`, else its key.
            let key = scope
                .entry
                .as_ref()
                .and_then(|e| e.get("bundle_key"))
                .and_then(|k| if let crate::cco::Val::Str(k) = k { Some(k.clone()) } else { None })
                .or_else(|| scope.entry_key.clone());
            if let Some(key) = key {
                let mut vars = (*s.vars).clone();
                for (prop, prefix) in props {
                    if let Some(v) = self.loc.get(&format!("{prefix}{key}")) {
                        vars.insert((*prop).into(), crate::cco::Val::Str(v.clone()));
                    }
                }

                s.vars = Rc::new(vars);
            }
        } else if cb.object_id.as_deref() == Some("CcoCampaignCharacterPost")
            && let Some(crate::cco::Val::Str(post)) = scope.vars.get("__postKey")
            && let Some(title) = ctx.db.post_title(post, &ctx.perspective, self.loc)
        {
            let mut vars = (*s.vars).clone();
            vars.insert("Name".into(), crate::cco::Val::Str(title));
            s.vars = Rc::new(vars);
        }

        crate::cco::eval_text_label(f, &s, Some(self.loc))
    }

    /// A state's text as the game shows it (3K), finished: see [`Self::state_raw_text`] and [`Self::finish_text`].
    fn state_text(&self, x: &Doc, state: usize) -> Option<String> {
        self.state_raw_text(x, state).map(|t| self.finish_text(&t, &Scope::default()))
    }

    /// `{{tr:}}` replacements and line breaks, `{{CcoScriptObject:...}}` tokens evaluated, the markup taken out (drawn plain).
    fn finish_text(&self, raw: &str, scope: &Scope) -> String {
        let t = crate::loc::resolve_text(raw, self.loc);
        let t = if self.context.is_some() { crate::cco::resolve_inline_tokens(&t, scope, Some(self.loc)) } else { t };
        crate::loc::strip_markup(&t)
    }

    /// A state's text before replacements: the loc string of its `textlabel` when `textlocalised`, else its literal text.
    fn state_raw_text(&self, x: &Doc, state: usize) -> Option<String> {
        let literal = x.get(state, "text").map(|t| String::from_utf8_lossy(&decode_entities(t.as_bytes())).into_owned());
        let label = x.get(state, "textlabel").filter(|l| !l.is_empty());
        match label {
            Some(l) if x.get(state, "textlocalised").as_deref() == Some("true") => {
                self.loc.get(&format!("{}{l}", crate::loc::UIED_TEXT)).cloned().or(literal)
            }
            _ => literal,
        }
    }

    /// The template state an instance draws: the one named like the instance's current state, else the template's current, default,
    /// `active` or first.
    fn template_state(x: &Doc, comp: usize, td: &Doc, tc: usize) -> Option<usize> {
        let states = td.states(tc);
        let cur = x.get(comp, "currentstate");
        let name = x
            .child(comp, "state_uniqueguids")
            .and_then(|sug| x.children(sug).iter().copied().find(|&s| x.get(s, "uniqueguid") == cur).and_then(|s| x.get(s, "name")));
        if let Some(n) = name
            && let Some(s) = states.iter().copied().find(|&s| td.get(s, "name").as_deref() == Some(n.as_str()))
        {
            return Some(s);
        }

        let cur = td.get(tc, "currentstate").or_else(|| td.get(tc, "defaultstate"));
        cur.and_then(|g| states.iter().copied().find(|&s| crate::twui::guid_of(td.d, s).as_deref() == Some(g.as_str())))
            .or_else(|| states.iter().copied().find(|&s| td.get(s, "name").as_deref() == Some("active")))
            .or(states.first().copied())
    }

    /// The pictures of `state` of component `comp` of the layout `x` (the layout itself, or a template); `overrides` replace the
    /// component's images by slot; `resize`: the images resize and re-dock from the state's size to the rectangle (a template's, or the
    /// game's rules).
    #[allow(clippy::too_many_arguments)]
    fn images(&mut self, entry: usize, x: Doc, comp: usize, state: usize, rect: Rect, overrides: &[String], resize: bool) {
        let Some(metrics) = x.child(state, "imagemetrics") else { return };
        let mask = x.get(comp, "maskimage");
        let mut paths: HashMap<String, String> = HashMap::new();
        let mut sizes: HashMap<String, (Option<f32>, Option<f32>)> = HashMap::new();
        if let Some(cis) = x.child(comp, "componentimages") {
            for (slot, &ci) in x.children(cis).iter().enumerate() {
                let Some(g) = crate::twui::guid_of(x.d, ci) else { continue };
                let over = overrides.get(slot).filter(|p| !p.is_empty()).cloned();
                if let Some(p) = over.or_else(|| x.get(ci, "imagepath").filter(|p| !p.is_empty())) {
                    paths.insert(g.clone(), p);
                }

                sizes.insert(g, (x.num_opt(ci, "width"), x.num_opt(ci, "height")));
            }
        }

        let has_setter = crate::twui::subtree(x.d, comp)
            .into_iter()
            .any(|i| x.name(i) == "callback_with_context" && x.get(i, "callback_id").as_deref() == Some("ContextImageSetter"));
        struct One {
            path: String,
            colour: [u8; 4],
            margins: [f32; 4],
            tiled: bool,
            e: EngineImage,
            hf: f32,
            vf: f32,
        }

        let mut list: Vec<One> = vec![];
        for &img in x.children(metrics) {
            if x.name(img) != "image" {
                continue;
            }

            let Some(ci) = x.get(img, "componentimage") else { continue };
            if mask.as_deref() == Some(ci.as_str()) {
                continue;
            }

            let path = paths.get(&ci).cloned();
            let ci_size = sizes.get(&ci).copied().unwrap_or_default();
            let (hf, vf, _) = dock_info(x.get(img, "dockpoint").as_deref());
            let (ox, oy) = x.vec2(img, "offset", (0.0, 0.0));
            let w = if self.engine { Some(x.num(Some(img), "width", ENGINE_DEFAULT_SIZE)) } else { x.num_opt(img, "width").or(ci_size.0) };
            let h =
                if self.engine { Some(x.num(Some(img), "height", ENGINE_DEFAULT_SIZE)) } else { x.num_opt(img, "height").or(ci_size.1) };
            let colour = parse_colour(x.get(img, "colour").as_deref());
            let path = match path {
                Some(p) => p,
                None => {
                    // A textureless image: drawn as a solid quad when it is a hairline (divider lines), never a large one.
                    if has_setter || !(w.is_some_and(|w| h.is_some_and(|h| w.min(h) <= 4.0))) {
                        continue;
                    }

                    String::new()
                }
            };
            let m = x
                .get(img, "margin")
                .map(|v| v.split(',').map(|s| leading_number(s).unwrap_or(0.0)).collect::<Vec<_>>())
                .unwrap_or_default();
            // The layout's (left, top, right, bottom) as the draw list's (top, right, bottom, left).
            let margins = if m.len() >= 4 { [m[1], m[2], m[3], m[0]] } else { [0.0; 4] };
            let flag = |k: &str| x.get(img, k).as_deref() != Some("false");
            let on = |k: &str| x.get(img, k).as_deref() == Some("true");
            list.push(One {
                path,
                colour,
                margins,
                tiled: on("tile"),
                e: EngineImage {
                    w: w.unwrap_or(rect.w),
                    h: h.unwrap_or(rect.h),
                    ox,
                    oy,
                    dockpoint: x.get(img, "dockpoint"),
                    dock_offset: x.vec2(img, "dock_offset", (0.0, 0.0)),
                    can_resize_w: flag("canresizewidth"),
                    can_resize_h: flag("canresizeheight"),
                    relative: on("isrelativeresize"),
                    aspect_locked: on("isaspectratiolocked"),
                },
                hf,
                vf,
            });
        }

        let placed: Vec<EngineImage> = if self.engine || resize {
            let all: Vec<EngineImage> = list.iter().map(|o| o.e.clone()).collect();
            resize_state_images(
                &all,
                x.num(Some(state), "width", ENGINE_DEFAULT_SIZE),
                x.num(Some(state), "height", ENGINE_DEFAULT_SIZE),
                rect.w,
                rect.h,
            )
        } else {
            list.iter().map(|o| o.e.clone()).collect()
        };

        for (o, p) in list.iter().zip(placed) {
            let (px, py) = if self.engine || resize {
                (rect.x + p.ox, rect.y + p.oy)
            } else {
                let ox = if o.hf == 0.5 { 0.0 } else { p.ox };
                let oy = if o.vf == 0.5 { 0.0 } else { p.oy };
                (rect.x + o.hf * rect.w - o.hf * p.w + ox, rect.y + o.vf * rect.h - o.vf * p.h + oy)
            };
            self.out.items.push(DrawItem {
                entry,
                x: px,
                y: py,
                w: p.w,
                h: p.h,
                kind: DrawKind::Image {
                    path: normalize_image_path(&o.path),
                    tiled: o.tiled,
                    flip_x: false,
                    flip_y: false,
                    tint: o.colour,
                    margins: o.margins,
                },
            });
        }
    }

    /// Text `raw` drawn with the text attributes of `state` of the layout `x`.
    fn text(&mut self, entry: usize, x: Doc, state: usize, raw: Option<String>, rect: Rect) {
        let Some(text) = raw.filter(|t| !t.is_empty()) else { return };

        // The state's font category decides face, size, colour and leading, as in game; too tall a text for its box shrinks to fit.
        let cat = x.get(state, "fontcat_name").and_then(|c| self.cats.get(&c));
        let (font, mut size, colour) = match cat {
            Some(c) => (c.font.clone(), c.size, c.colour.clone().or_else(|| x.get(state, "font_m_colour"))),
            None => (
                x.get(state, "font_m_font_name").unwrap_or_default(),
                x.num(Some(state), "font_m_size", 13.0),
                x.get(state, "font_m_colour"),
            ),
        };
        let leading = cat.and_then(|c| c.leading).or_else(|| x.num_opt(state, "font_m_leading")).unwrap_or(0.0);
        if x.get(state, "texthbehaviour").as_deref() != Some("Resize")
            && let Some(h) = x.num_opt(state, "height").filter(|h| *h > 0.0)
        {
            let cap = (h - leading) / 1.22;
            if cap > 0.0 && cap < size {
                size = (cap * 4.0).round() / 4.0;
            }
        }

        let halign = match x.get(state, "texthalign").as_deref() {
            Some("Center") => 1,
            Some("Right") => 2,
            _ => 0,
        };
        let valign = match x.get(state, "textvalign").as_deref() {
            Some("Top") => 0,
            _ => 1,
        };
        let (il, ir) = x.vec2(state, "textxoffset", (0.0, 0.0));
        let (it, ib) = x.vec2(state, "textyoffset", (0.0, 0.0));
        self.out.items.push(DrawItem {
            entry,
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            kind: DrawKind::Text {
                text,
                color: parse_colour(colour.as_deref().or(Some("#FFFFFFFF"))),
                size,
                halign,
                valign,
                font,
                category: String::new(),
                inset: [il as i32, it as i32, ir as i32, ib as i32],
            },
        });
    }
}

/// A list's rows from the data in scope: the court's `CharacterList` (the character of the post, none assigned yet), `TableValue.Value` (the
/// published table as script nodes), the tiers of a pooled resource (`RangedTierList`: the `tier_*` rows a script has for them, `.Reverse`,
/// `.Skip(n)`), a row's `item_list` (`.Filter(...)`), else the named table of the data pack, whole (its own `.Filter` is not applied).
pub fn list_entries(cbs: &[Callback], scope: &Scope) -> Vec<crate::cco::Entry> {
    use crate::cco::{Entry, Val, eval_condition, script_nodes, to_entries};
    let Some(cb) = cbs.iter().find(|c| c.id == "List" || c.id == "ContextList") else { return vec![] };
    let scope = &scope.for_object(cb.object_id.as_deref());
    let f = cb.func.clone().unwrap_or_default();
    let f = f.trim();
    if f.contains("CharacterList") {
        return vec![];
    }

    // An effect bundle's effects (the bundle bound as the row by a ContextPropagator), filtered by the list's `condition_func0` (an
    // undecided condition keeps the row).
    if f == "EffectList" {
        let Some(Val::List(rows)) = scope.entry.as_ref().and_then(|e| e.get("EffectList")) else { return vec![] };
        let cond = cb.properties.iter().find(|(n, _)| n == "condition_func0").map(|(_, v)| v.trim()).filter(|v| !v.is_empty());
        return rows
            .iter()
            .enumerate()
            .map(|(i, value)| Entry { key: i.to_string(), value: value.clone() })
            .filter(|e| {
                cond.is_none_or(|c| {
                    eval_condition(
                        c,
                        &Scope {
                            entry: Some(e.value.clone()),
                            this_entry: Some(e.value.clone()),
                            entry_key: Some(e.key.clone()),
                            ..scope.clone()
                        },
                    ) != Some(false)
                })
            })
            .collect();
    }

    if f.contains("TableValue") && (f.contains("TableValue.Value") || f.contains("TableValue .Value")) && !f.contains("ValueForKey") {
        return script_nodes(scope.data_pack.as_ref())
            .into_iter()
            .enumerate()
            .map(|(i, value)| Entry { key: i.to_string(), value })
            .collect();
    }

    if f.contains("RangedTierList") {
        let tier = |k: &str| k.trim_end().rsplit(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        let mut rows = to_entries(scope.data_pack.as_ref());
        rows.retain(|e| e.key.to_lowercase().starts_with("tier_"));
        rows.sort_by_key(|e| tier(&e.key));
        if f.contains(".Reverse") {
            rows.reverse();
        }

        if let Some(n) = f.split(".Skip(").nth(1).and_then(|r| r.split(')').next()).and_then(|n| n.trim().parse::<usize>().ok()) {
            rows = rows.into_iter().skip(n).collect();
        }

        return rows;
    }

    if f.contains("item_list")
        && !f.contains("TableValue")
        && let Some(items) = scope.entry.as_ref().and_then(|e| e.get("item_list"))
    {
        let mut rows = to_entries(Some(items));
        if let Some(cond) = f.rsplit_once(".Filter(").map(|(_, c)| c.trim_end().trim_end_matches(')')) {
            rows.retain(|e| {
                eval_condition(
                    cond,
                    &Scope {
                        entry: Some(e.value.clone()),
                        this_entry: Some(e.value.clone()),
                        entry_key: Some(e.key.clone()),
                        ..scope.clone()
                    },
                ) == Some(true)
            });
        }

        return rows;
    }

    // `TableValue.ValueForKey("k")` or `TableValue.k`.
    let key = if let Some(r) = f.split("TableValue.ValueForKey(").nth(1) {
        r.trim_start().strip_prefix('"').and_then(|r| r.split('"').next()).map(str::to_owned)
    } else {
        f.split("TableValue.")
            .nth(1)
            .map(|r| r.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>())
            .filter(|k| !k.is_empty())
    };
    match (key, &scope.data_pack) {
        (Some(k), Some(pack @ Val::Map(_))) => to_entries(pack.get(&k)),
        _ => vec![],
    }
}

/// An instance's images by slot: its `override_images`, else the names of its `component_image_uniqueguids`.
fn overrides_of(x: &Doc, comp: usize) -> Vec<String> {
    if let Some(ov) = x.child(comp, "override_images") {
        return x
            .children(ov)
            .iter()
            .filter(|&&e| x.name(e) == "element")
            .map(|&e| x.get(e, "value").unwrap_or_default().replace('\\', "/"))
            .collect();
    }

    x.child(comp, "component_image_uniqueguids")
        .map(|c| x.children(c).iter().map(|&e| x.get(e, "name").unwrap_or_default().replace('\\', "/")).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout drawn into a screen of `screen` (None: the root's own size), without templates or loc strings.
    fn layout(d: &XmlDoc, cats: &FontCats, screen: Option<(f32, f32)>) -> TwuiDraw {
        let loc = HashMap::new();
        layout_with(d, &LayoutInputs { cats, screen, load: &|_| None, preview_lists: false, loc: &loc, context: None })
    }

    const FILE: &str = r##"<?xml version="1.0"?>
<layout version="135">
	<hierarchy>
		<root this="R">
			<panel this="P">
				<label this="L"/>
			</panel>
			<hidden this="H"/>
		</root>
	</hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS">
			<states><s this="RS" width="1920" height="1080"/></states>
		</root>
		<panel this="P" id="panel" offset="100.00,50.00" docking="Center" currentstate="PS">
			<componentimages><component_image this="CI" imagepath="ui/skins/default/panel.png"/></componentimages>
			<states><s this="PS" width="400" height="300">
				<imagemetrics><image componentimage="CI" width="400" height="300" colour="#FF0000FF" margin="10,20,30,40"/></imagemetrics>
			</s></states>
		</panel>
		<label this="L" id="label" offset="10.00,20.00" currentstate="LS">
			<states><s this="LS" width="200" height="30" text="Hi &amp; bye" texthalign="Center" font_m_font_name="FiraSans-Regular" font_m_size="13" font_m_colour="#000000FF"/></states>
		</label>
		<hidden this="H" id="hidden" visible="false"/>
	</components>
</layout>
"##;

    #[test]
    fn a_layout_as_it_loads() {
        let d = XmlDoc::parse(FILE.as_bytes().to_vec()).unwrap();
        let out = layout(&d, &FontCats::new(), None);
        assert_eq!(out.canvas, Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 });
        assert_eq!(out.guids, ["R", "P", "L"], "the hidden component is not drawn");
        // The top-level panel re-docks to the centre (the game adopts it into the screen): (1920 - 400) / 2, (1080 - 300) / 2.
        assert_eq!(out.rects[1], Rect { x: 760.0, y: 390.0, w: 400.0, h: 300.0 });
        // Its child keeps parent + offset.
        assert_eq!(out.rects[2], Rect { x: 770.0, y: 410.0, w: 200.0, h: 30.0 });
        let DrawKind::Image { path, tint, margins, .. } = &out.items[0].kind else { panic!("{:?}", out.items) };
        assert_eq!((path.as_str(), *tint, *margins), ("ui/skins/default/panel.png", [255, 0, 0, 255], [20.0, 30.0, 40.0, 10.0]));
        let DrawKind::Text { text, halign, color, .. } = &out.items[1].kind else { panic!() };
        assert_eq!((text.as_str(), *halign, *color), ("Hi & bye", 1, [0, 0, 0, 255]));

        // A smaller screen: the panel scales with it (resizing is allowed by default) and stays centred: 400 x 1280 / 1920 = 267 wide.
        let small = layout(&d, &FontCats::new(), Some((1280.0, 720.0)));
        assert_eq!(small.rects[1], Rect { x: 506.0, y: 260.0, w: 267.0, h: 200.0 });
    }

    #[test]
    fn localised_text() {
        let file = r##"<layout version="135"><hierarchy><root this="R"><t this="T"/></root></hierarchy><components>
            <root this="R" id="root" currentstate="RS"><states><s this="RS" width="100" height="100"/></states></root>
            <t this="T" id="t" currentstate="TS"><states><s this="TS" width="50" height="20" text="literal" textlocalised="true" textlabel="t_lbl"/></states></t>
            </components></layout>"##;
        let d = XmlDoc::parse(file.as_bytes().to_vec()).unwrap();
        let text = |loc: &HashMap<String, String>| {
            let cats = FontCats::new();
            let out =
                layout_with(&d, &LayoutInputs { cats: &cats, screen: None, load: &|_| None, preview_lists: false, loc, context: None });
            out.items.iter().find_map(|i| match &i.kind {
                DrawKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
        };
        assert_eq!(text(&HashMap::new()).as_deref(), Some("literal"));
        let loc = HashMap::from([
            ("uied_component_texts_localised_string_t_lbl".to_owned(), "[[col:red]]Hello[[/col]] {{tr:who}}".to_owned()),
            ("ui_text_replacements_localised_text_who".to_owned(), "world".to_owned()),
        ]);
        assert_eq!(text(&loc).as_deref(), Some("Hello world"));
    }

    #[test]
    fn font_categories() {
        let cats = parse_font_categories(br##"<font_categories version="1"><font name="chat" leading="7" colour="#000000FF"><thresholds><threshold font_name="FiraSans-Regular" size="12"/></thresholds></font></font_categories>"##);
        assert_eq!(
            cats["chat"],
            FontCat { font: "FiraSans-Regular".into(), size: 12.0, leading: Some(7.0), colour: Some("#000000FF".into()) }
        );
    }

    const TEMPLATE: &str = r##"<layout version="135">
	<hierarchy><root this="TR"><btn this="TB"><btn_label this="TL"/></btn></root></hierarchy>
	<components>
		<root this="TR" id="root"/>
		<btn this="TB" id="btn" currentstate="TS1">
			<componentimages>
				<component_image this="TI0" imagepath="ui/skins/default/btn_frame.png"/>
				<component_image this="TI1" imagepath="ui/skins/default/btn_icon.png"/>
			</componentimages>
			<states>
				<s this="TS1" name="active" width="32" height="32" font_m_font_name="Iskra-Bold" font_m_size="15" texthalign="Center">
					<imagemetrics>
						<image componentimage="TI0" width="32" height="32"/>
						<image componentimage="TI1" width="16" height="16" offset="8.00,8.00" dockpoint="Center"/>
					</imagemetrics>
				</s>
				<s this="TS2" name="hover" width="32" height="32"/>
			</states>
		</btn>
		<btn_label this="TL" id="btn_label" currentstate="TLS">
			<componentimages><component_image this="TLI" imagepath="ui/skins/default/label_bg.png"/></componentimages>
			<states><s this="TLS" name="active" width="20" height="10"><imagemetrics><image componentimage="TLI" width="20" height="10"/></imagemetrics></s></states>
		</btn_label>
	</components>
</layout>
"##;

    const INSTANCE: &str = r##"<layout version="135">
	<hierarchy><root this="R"><close this="C"><btn_label this="CL"/></close></root></hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS"><states><s this="RS" width="200" height="100"/></states></root>
		<close this="C" id="close" offset="10.00,10.00" dimensions="64,64" template_id="my_btn" currentstate="IS1">
			<state_uniqueguids><state_uniqueguid name="active" uniqueguid="IS1"/></state_uniqueguids>
			<override_images><element value="ui\skins\default\my_frame.png"/></override_images>
		</close>
		<btn_label this="CL" id="btn_label" offset="0.00,0.00" dimensions="20,10" part_of_template="true"/>
	</components>
</layout>
"##;

    #[test]
    fn templated_components_draw_their_template() {
        let t = Rc::new(XmlDoc::parse(TEMPLATE.as_bytes().to_vec()).unwrap());
        let d = XmlDoc::parse(INSTANCE.as_bytes().to_vec()).unwrap();
        let load = |path: &str| (path == "ui/templates/my_btn.twui.xml").then(|| t.clone());
        let loc = HashMap::new();
        let out = layout_with(
            &d,
            &LayoutInputs { cats: &FontCats::new(), screen: None, load: &load, preview_lists: false, loc: &loc, context: None },
        );
        assert_eq!(out.guids, ["R", "C", "CL"]);
        let imgs: Vec<(String, Rect)> = out
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                DrawKind::Image { path, .. } => Some((path.clone(), Rect { x: i.x, y: i.y, w: i.w, h: i.h })),
                _ => None,
            })
            .collect();
        // Slot 0 overridden; the template's 32 x 32 state drawn at the instance's 64 x 64: the frame scales, the centred icon re-docks.
        assert_eq!(imgs[0], ("ui/skins/default/my_frame.png".to_owned(), Rect { x: 10.0, y: 10.0, w: 64.0, h: 64.0 }));
        assert_eq!(imgs[1], ("ui/skins/default/btn_icon.png".to_owned(), Rect { x: 26.0, y: 26.0, w: 32.0, h: 32.0 }));
        // The template part takes its counterpart in the template.
        assert_eq!(imgs[2].0, "ui/skins/default/label_bg.png");
        // Without templates, nothing but the rectangles.
        assert!(layout(&d, &FontCats::new(), None).items.is_empty());
    }

    const LISTS: &str = r##"<layout version="135">
	<hierarchy><root this="R"><list this="L"><row this="W"/></list><slot this="S"/></root></hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS"><states><s this="RS" width="300" height="200"/></states></root>
		<list this="L" id="list" offset="10.00,10.00" currentstate="LS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextList"/></callbackwithcontextlist>
			<states><s this="LS" width="100" height="100"/></states>
		</list>
		<row this="W" id="row" visible="false" currentstate="WS"><states><s this="WS" width="80" height="20" text="row"/></states></row>
		<slot this="S" id="slot" offset="150.00,50.00" currentstate="SS">
			<callbackwithcontextlist><callback_with_context callback_id="ComponentCreator">
				<child_m_user_properties><property name="layout" value="ui\campaign ui\my_slot"/></child_m_user_properties>
			</callback_with_context></callbackwithcontextlist>
			<states><s this="SS" width="60" height="60"/></states>
		</slot>
	</components>
</layout>
"##;

    const SLOT: &str = r##"<layout version="135">
	<hierarchy><root this="SR"><widget this="SW"/></root></hierarchy>
	<components>
		<root this="SR" id="root" currentstate="SRS"><states><s this="SRS" width="1920" height="1080"/></states></root>
		<widget this="SW" id="widget" offset="500.00,500.00" currentstate="SWS"><states><s this="SWS" width="40" height="30" text="in slot"/></states></widget>
	</components>
</layout>
"##;

    #[test]
    fn lists_preview_their_row_and_creators_embed_their_layout() {
        let d = XmlDoc::parse(LISTS.as_bytes().to_vec()).unwrap();
        let slot = Rc::new(XmlDoc::parse(SLOT.as_bytes().to_vec()).unwrap());
        let load = |path: &str| (path == "ui/campaign ui/my_slot.twui.xml").then(|| slot.clone());

        // Without a preview, an empty list draws nothing (its hidden row stays hidden).
        let (cats, loc) = (FontCats::new(), HashMap::new());
        let inputs = |preview_lists| LayoutInputs { cats: &cats, screen: None, load: &load, preview_lists, loc: &loc, context: None };
        let out = layout_with(&d, &inputs(false));
        assert_eq!(out.guids, ["R", "L", "S", "S"], "the creator's component stands for what its layout draws");

        // Previewing: the row once, at the list's corner, though it is hidden.
        let out = layout_with(&d, &inputs(true));
        assert_eq!(out.guids, ["R", "L", "W", "S", "S"]);
        assert_eq!(out.rects[2], Rect { x: 10.0, y: 10.0, w: 80.0, h: 20.0 });

        // The creator's layout: its widget at the slot's corner, not at its own offset.
        assert_eq!(out.rects[4], Rect { x: 150.0, y: 50.0, w: 40.0, h: 30.0 });
        assert!(out.items.iter().any(|i| matches!(&i.kind, DrawKind::Text { text, .. } if text == "in slot")));
    }

    const COURT: &str = r##"<layout version="135">
	<hierarchy><root this="R"><office this="O"/><nanman_only this="N"/><shown this="V"/></root></hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS"><states><s this="RS" width="400" height="300"/></states></root>
		<office this="O" id="3k_main_court_offices_prime_minister" offset="10.00,10.00" currentstate="OS">
			<callbackwithcontextlist>
				<callback_with_context callback_id="ContextPropagator" context_function_id="GovermentPostForKey(self.Id)"/>
				<callback_with_context callback_id="ComponentCreator"><child_m_user_properties><property name="layout" value="ui/slot"/></child_m_user_properties></callback_with_context>
			</callbackwithcontextlist>
			<states><s this="OS" width="100" height="50"/></states>
		</office>
		<nanman_only this="N" id="nanman_only" currentstate="NS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextVisibilitySetter" context_function_id="SubcultureRecordContext.Key == &quot;3k_dlc06_subculture_nanman&quot;"/></callbackwithcontextlist>
			<states><s this="NS" width="10" height="10"/></states>
		</nanman_only>
		<shown this="V" id="shown" visible="false" currentstate="VS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextVisibilitySetter" context_function_id="PlayersFaction.Key == &quot;3k_main_faction_cao_cao&quot;"/></callbackwithcontextlist>
			<states><s this="VS" width="10" height="10"/></states>
		</shown>
	</components>
</layout>
"##;

    const SLOT_LABEL: &str = r##"<layout version="135">
	<hierarchy><root this="SR"><header this="H"/></root></hierarchy>
	<components>
		<root this="SR" id="root" currentstate="SRS"><states><s this="SRS" width="1920" height="1080"/></states></root>
		<header this="H" id="header" currentstate="HS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextTextLabel" context_object_id="CcoCampaignCharacterPost" context_function_id="ToUpper(Name)"/></callbackwithcontextlist>
			<states><s this="HS" width="80" height="20" text="dy_post"/></states>
		</header>
	</components>
</layout>
"##;

    #[test]
    fn contexts_drive_visibility_and_titles() {
        use crate::ui_db::{Faction, PostTitle, UiDb};
        let d = XmlDoc::parse(COURT.as_bytes().to_vec()).unwrap();
        let slot = Rc::new(XmlDoc::parse(SLOT_LABEL.as_bytes().to_vec()).unwrap());
        let load = |path: &str| (path == "ui/slot.twui.xml").then(|| slot.clone());
        let db = UiDb {
            factions: vec![Faction { key: "3k_main_faction_cao_cao".into(), subculture: "3k_main_chinese".into() }],
            cultures: HashMap::from([("3k_main_chinese".into(), "3k_main_chinese".into())]),
            campaigns: vec!["3k_main_campaign_map".into()],
            campaign_factions: HashMap::from([("3k_main_campaign_map".into(), vec!["3k_main_faction_cao_cao".into()])]),
            posts: vec![PostTitle {
                position: "3k_main_court_offices_prime_minister".into(),
                title: "Chancellor".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let loc = HashMap::new();
        let perspective = db.default_perspective();
        let root = db.players_scope(&perspective, &loc);
        let ctx = UiContext { db: Rc::new(db), perspective, root, packs: HashMap::new() };
        let cats = FontCats::new();
        let texts = |context| {
            let out = layout_with(&d, &LayoutInputs { cats: &cats, screen: None, load: &load, preview_lists: true, loc: &loc, context });
            let t: Vec<String> = out
                .items
                .iter()
                .filter_map(|i| match &i.kind {
                    DrawKind::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect();
            (out.guids, t)
        };

        // Static: the nanman part shows, the hidden one does not, the title is the placeholder.
        let (g, t) = texts(None);
        assert_eq!(g, ["R", "O", "O", "N"]);
        assert_eq!(t, ["dy_post"]);

        // For Cao Cao: the nanman part hides, the setter shows the hidden one, the office's title.
        let (g, t) = texts(Some(&ctx));
        assert_eq!(g, ["R", "O", "O", "V"]);
        assert_eq!(t, ["CHANCELLOR"]);
    }

    const DATA_LIST: &str = r##"<layout version="135">
	<hierarchy><root this="R"><panel this="P"><list this="L"><row this="W"><done this="D"/></row></list></panel></root></hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS"><states><s this="RS" width="400" height="300"/></states></root>
		<panel this="P" id="panel" currentstate="PS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextInitScriptObject"><child_m_user_properties><property name="script_id" value="my_panel"/></child_m_user_properties></callback_with_context></callbackwithcontextlist>
			<states><s this="PS" width="400" height="300"/></states>
		</panel>
		<list this="L" id="list" currentstate="LS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextList" context_object_id="CcoScriptObject" context_function_id="TableValue.rows"/></callbackwithcontextlist>
			<states><s this="LS" width="200" height="200"/></states>
			<LayoutEngine type="List" spacing="0.00,5.00"/>
		</list>
		<row this="W" id="row" visible="false" currentstate="WS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextTextLabel" context_object_id="CcoScriptTableNode" context_function_id="ValueForKey(&quot;name&quot;)"/></callbackwithcontextlist>
			<states><s this="WS" width="100" height="20" text="dy_row"/></states>
		</row>
		<done this="D" id="done" currentstate="DS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextVisibilitySetter" context_object_id="CcoScriptTableNode" context_function_id="done == true"/></callbackwithcontextlist>
			<states><s this="DS" width="10" height="10"/></states>
		</done>
	</components>
</layout>
"##;

    #[test]
    fn lists_fill_from_the_script_data() {
        let d = XmlDoc::parse(DATA_LIST.as_bytes().to_vec()).unwrap();
        let pack =
            crate::lua::parse_table(r#"{ rows = { { name = "First blood", done = true }, { name = "Veteran", done = false } } }"#).unwrap();
        assert_eq!(script_ids(&d), ["my_panel"]);
        let ctx = UiContext { packs: HashMap::from([("my_panel".to_owned(), pack)]), ..Default::default() };
        let (cats, loc) = (FontCats::new(), HashMap::new());
        let out = layout_with(
            &d,
            &LayoutInputs { cats: &cats, screen: None, load: &|_| None, preview_lists: true, loc: &loc, context: Some(&ctx) },
        );
        let texts: Vec<String> = out
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                DrawKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["First blood", "Veteran"]);
        // Two rows stacked by the list's engine, the done marker only on the first.
        assert_eq!(out.guids, ["R", "P", "L", "W", "D", "W"]);
        let rows: Vec<Rect> = out.guids.iter().zip(&out.rects).filter(|(g, _)| *g == "W").map(|(_, r)| *r).collect();
        assert_eq!((rows[0].y, rows[1].y), (0.0, 25.0));

        // The other way round: the first row (the one with the marker) at the bottom.
        let d = XmlDoc::parse(DATA_LIST.replace("spacing=", "reverse_order=\"true\" spacing=").into_bytes()).unwrap();
        let out = layout_with(
            &d,
            &LayoutInputs { cats: &cats, screen: None, load: &|_| None, preview_lists: true, loc: &loc, context: Some(&ctx) },
        );
        assert_eq!(out.guids, ["R", "P", "L", "W", "D", "W"]);
        assert_eq!((out.rects[3].y, out.rects[5].y), (25.0, 0.0));
    }

    #[test]
    fn the_tiers_of_a_resource_are_no_other_table() {
        let list = [Callback {
            id: "ContextList".into(),
            func: Some("PooledResourceContext.RangedTierList.Reverse".into()),
            ..Default::default()
        }];
        let rows = |data: &str| {
            let scope = Scope { data_pack: crate::lua::parse_table(data), ..Default::default() };
            list_entries(&list, &scope).into_iter().map(|e| e.key).collect::<Vec<_>>()
        };
        assert_eq!(rows("{ tier_1 = {}, tier_2 = {}, other = {} }"), ["tier_2", "tier_1"]);
        assert!(rows("{ missions = {}, rewards = {} }").is_empty());
    }

    #[test]
    fn an_image_setter_for_a_picture_that_is_not_there() {
        let file = |slot: &str| {
            format!(
                r##"<layout version="135"><hierarchy><root this="R"><p this="P"/></root></hierarchy><components>
                <root this="R" id="root" currentstate="RS"><states><s this="RS" width="100" height="100"/></states></root>
                <p this="P" id="p" currentstate="PS">
                <callbackwithcontextlist><callback_with_context callback_id="ContextImageSetter" context_function_id="&quot;ui/b.png&quot;"><child_m_user_properties><property name="image_index" value="{slot}"/></child_m_user_properties></callback_with_context></callbackwithcontextlist>
                <componentimages><component_image this="I" imagepath="ui/a.png"/></componentimages>
                <states><s this="PS" width="50" height="20"><imagemetrics><image componentimage="I" width="50" height="20"/></imagemetrics></s></states></p>
                </components></layout>"##
            )
        };
        let (cats, loc, ctx) = (FontCats::new(), HashMap::new(), UiContext::default());
        for (slot, want) in [("0", "ui/b.png"), ("1", "ui/a.png"), ("18446744073709551615", "ui/a.png")] {
            let d = XmlDoc::parse(file(slot).into_bytes()).unwrap();
            let inputs = LayoutInputs { cats: &cats, screen: None, load: &|_| None, preview_lists: true, loc: &loc, context: Some(&ctx) };
            let out = layout_with(&d, &inputs);
            let DrawKind::Image { path, .. } = &out.items[0].kind else { panic!("{:?}", out.items) };
            assert_eq!(path, want, "slot {slot}");
        }
    }

    const BUNDLES: &str = r##"<layout version="135">
	<hierarchy><root this="R"><panel this="P"><list this="L"><row this="W"><title this="T"/><key this="K"/><effects this="E"><effect this="F"/></effects></row></list></panel></root></hierarchy>
	<components>
		<root this="R" id="root" currentstate="RS"><states><s this="RS" width="400" height="300"/></states></root>
		<panel this="P" id="panel" currentstate="PS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextInitScriptObject"><child_m_user_properties><property name="script_id" value="rewards"/></child_m_user_properties></callback_with_context></callbackwithcontextlist>
			<states><s this="PS" width="400" height="300"/></states>
		</panel>
		<list this="L" id="list" currentstate="LS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextList" context_object_id="CcoScriptObject" context_function_id="TableValue.rewards"/></callbackwithcontextlist>
			<states><s this="LS" width="200" height="300"/></states>
		</list>
		<row this="W" id="row" currentstate="WS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextPropagator" context_object_id="CcoScriptTableNode" context_function_id="EffectBundleFromKey(bundle_key)"/></callbackwithcontextlist>
			<states><s this="WS" width="200" height="60"/></states>
		</row>
		<title this="T" id="title" currentstate="TS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextTextLabel" context_object_id="CcoEffectBundle" context_function_id="ToUpper(Name)"/></callbackwithcontextlist>
			<states><s this="TS" width="200" height="20" text="dy_REALLY_LONG_NAME"/></states>
		</title>
		<key this="K" id="key" currentstate="KS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextTextLabel" context_object_id="CcoScriptTableNode" context_function_id="bundle_key"/></callbackwithcontextlist>
			<states><s this="KS" width="200" height="20" text="dy_key"/></states>
		</key>
		<effects this="E" id="effects" currentstate="ES">
			<callbackwithcontextlist><callback_with_context callback_id="ContextList" context_object_id="CcoEffectBundle" context_function_id="EffectList"><child_m_user_properties><property name="condition_func0" value="Value != 0"/></child_m_user_properties></callback_with_context></callbackwithcontextlist>
			<states><s this="ES" width="200" height="40"/></states>
		</effects>
		<effect this="F" id="effect" currentstate="FS">
			<callbackwithcontextlist><callback_with_context callback_id="ContextTextLabel" context_object_id="CcoEffect" context_function_id="LocalisedDescriptionWithoutScope"/></callbackwithcontextlist>
			<states><s this="FS" width="200" height="20" text="dy_effect"/></states>
		</effect>
	</components>
</layout>
"##;

    #[test]
    fn effect_bundles_from_the_db() {
        let d = XmlDoc::parse(BUNDLES.as_bytes().to_vec()).unwrap();
        let row = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        let loc: HashMap<String, String> = [
            ("effect_bundles_localised_title_b_known", "Iron Will"),
            ("effect_bundles_localised_title_b_text_only", "Only A Name"),
            ("effects_description_e_income", "Income: %+n"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let effects = crate::effects::EffectDb::from_rows(
            &[
                row(&[("effect_bundle_key", "b_known"), ("effect_key", "e_income"), ("effect_scope", ""), ("value", "10")]),
                row(&[("effect_bundle_key", "b_known"), ("effect_key", "e_zero"), ("effect_scope", ""), ("value", "0")]),
            ],
            &[],
            &loc,
        );
        let pack = crate::lua::parse_table(r#"{ rewards = { { bundle_key = "b_known" }, { bundle_key = "b_text_only" } } }"#).unwrap();
        let root = Scope { effects: Some(Rc::new(effects)), ..Default::default() };
        let ctx = UiContext { root, packs: HashMap::from([("rewards".to_owned(), pack)]), ..Default::default() };
        let cats = FontCats::new();
        let out = layout_with(
            &d,
            &LayoutInputs { cats: &cats, screen: None, load: &|_| None, preview_lists: true, loc: &loc, context: Some(&ctx) },
        );
        let texts: Vec<String> = out
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                DrawKind::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        // The known bundle: its title and its one non-zero effect, the script row's own label still reading the row (contexts are
        // typed); the bundle the tables lack: its title from the loc by its key.
        assert_eq!(texts, ["IRON WILL", "b_known", "Income: +10", "ONLY A NAME", "b_text_only"]);
    }

    /// A layout whose root holds `creators` components that embed `path` each.
    fn embedding(path: &str, creators: usize) -> Rc<XmlDoc> {
        let nodes: String = (0..creators).map(|i| format!(r#"<c{i} this="C{i}"/>"#)).collect();
        let comps: String = (0..creators)
            .map(|i| {
                format!(
                    r#"<c{i} this="C{i}" id="c{i}" currentstate="S{i}"><callbackwithcontextlist><callback_with_context callback_id="ComponentCreator"><child_m_user_properties><property name="layout" value="{path}"/></child_m_user_properties></callback_with_context></callbackwithcontextlist><states><s this="S{i}" width="10" height="10"/></states></c{i}>"#
                )
            })
            .collect();
        let xml = format!(
            r#"<layout version="135"><hierarchy><root this="R">{nodes}</root></hierarchy><components><root this="R" id="root" currentstate="RS"><states><s this="RS" width="100" height="100"/></states></root>{comps}</components></layout>"#
        );
        Rc::new(XmlDoc::parse(xml.into_bytes()).unwrap())
    }

    #[test]
    fn a_layout_that_embeds_itself_is_entered_once() {
        let (a, b) = (embedding("ui/b", 3), embedding("UI\\a", 3));
        let reads = std::cell::Cell::new(0);
        let load = |path: &str| {
            reads.set(reads.get() + 1);
            match path {
                "ui/a.twui.xml" => Some(a.clone()),
                "ui/b.twui.xml" => Some(b.clone()),
                _ => None,
            }
        };
        let (cats, loc) = (FontCats::new(), HashMap::new());
        let out = layout_with(&a, &LayoutInputs { cats: &cats, screen: None, load: &load, preview_lists: true, loc: &loc, context: None });
        // The layout itself, b in each of its three, a in each of theirs, and there b's boxes alone.
        assert_eq!(out.guids.len(), 1 + 3 + 9 + 27);
        assert_eq!(reads.get(), 3 + 9);
    }

    #[test]
    fn a_layout_nested_thousands_deep_stops() {
        let n = 5_000;
        let open: String = (0..n).map(|i| format!(r#"<c this="C{i}">"#)).collect();
        let comps: String =
            (0..n).map(|i| format!(r#"<c this="C{i}" id="c"><states><s this="S{i}" width="10" height="10"/></states></c>"#)).collect();
        let xml = format!(
            r#"<layout version="135"><hierarchy><root this="R">{open}{}</root></hierarchy><components><root this="R" id="root"/>{comps}</components></layout>"#,
            "</c>".repeat(n)
        );
        let d = XmlDoc::parse(xml.into_bytes()).unwrap();
        assert_eq!(layout(&d, &FontCats::new(), None).guids.len(), 1 + MAX_DEPTH);
        assert!(crate::twui::check_depth(&d).is_err());

        // Nor without a GUID to tell its components by.
        let nameless = format!("<layout><hierarchy><root>{}{}</root></hierarchy><components/></layout>", "<c>".repeat(n), "</c>".repeat(n));
        assert!(crate::twui::check_depth(&XmlDoc::parse(nameless.into_bytes()).unwrap()).is_err());
    }
}
