//! The window of the battle area generator's rules (`wce_terrain::bca::rules`): which file they are of, what each type is made on and
//! kept from, its deployment zones, and the settlement sets of the map no rule names. Edited as a draft; *Save* writes the projects' own
//! file, whichever they came from: the Assembly Kit's is never written.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, styled, theme};
use wce_terrain::bca::KEEP_UNUSED;
use wce_terrain::bca::rules::{List, RulesFile, TYPES, unnamed};
use wce_terrain::bca::{BcaType, Spec};
use wce_terrain_editor::MapDocument;
use wce_tile::battle_map::context::PlacedMap;
use wce_tile::battle_map::tile_db::TileDatabase;

use super::TerrainTool;
use super::areas::{Source, has_ambush, kit_file, own_rules, project_file, read_rules};

const TITLE: &str = "Battle area rules###battle_area_rules";

/// The lists: name, tip.
const LISTS: [(List, &str, &str); 3] = [
    (List::Infield, "Made on", "The tiles an area of this type is made on, at the tile's centre"),
    (List::Restriction, "Kept away from", "An area with one of these within 4 cells of its centre is not made"),
    (List::Deployment, "No deployment on", "The tiles left out of its deployment zones"),
];

/// The deployment categories the game's rules use.
const CATEGORIES: [&str; 2] = ["Coast", "River"];

/// The rules being edited.
struct Draft {
    file: RulesFile,
    spec: Spec,
    was: Vec<RulesFile>,

    /// Differs from the file in use.
    changed: bool,
    source: Source,
    placed: Arc<PlacedMap>,
    db: Arc<TileDatabase>,

    /// How many of the map's tiles are of each set, tile and variation; every name there is.
    counts: HashMap<String, usize>,
    names: Vec<String>,
    missing: Vec<String>,

    /// The type shown; none: what is for all of them.
    kind: Option<String>,
    list: List,
    filter: String,
    error: String,
}

#[derive(Default)]
pub struct RulesWindow {
    draft: Option<Draft>,
    opens: bool,
}

/// A tile's name in the lists, by its location and variation.
fn names_of(location: &str, variation: &str) -> [String; 3] {
    let l = location.replace('\\', "/");
    let tile = l.trim_matches('/').trim_start_matches("terrain/tiles/battle/").to_owned();
    let set = tile.split('/').next().unwrap_or_default().to_owned();
    let whole = format!("{tile}/{variation}");
    [set, tile, whole]
}

impl Draft {
    fn new(d: &MapDocument, source: Source, file: RulesFile) -> Self {
        let mut tiles: HashMap<(*const u8, *const u8), (usize, usize)> = HashMap::new();
        for (i, p) in d.placed.placements.iter().enumerate() {
            tiles.entry((p.location.as_ptr(), p.variation.as_ptr())).or_insert((i, 0)).1 += 1;
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (i, n) in tiles.into_values() {
            let p = &d.placed.placements[i];
            for name in names_of(&p.location, &p.variation) {
                *counts.entry(name).or_default() += n;
            }
        }

        let mut names = BTreeSet::new();
        for t in &d.db.tiles {
            for v in &t.variations {
                let [_, tile, whole] = names_of(&t.location, &v.location);
                names.extend(t.set.map(|s| d.db.sets[s].name.clone()));
                names.extend([tile, whole]);
            }
        }

        let mut out = Self {
            spec: Spec::default(),
            file,
            was: vec![],
            changed: false,
            source,
            placed: d.placed.clone(),
            db: d.db.clone(),
            counts,
            names: names.into_iter().collect(),
            missing: vec![],
            kind: Some("settlement_standard".to_owned()),
            list: List::Infield,
            filter: String::new(),
            error: String::new(),
        };
        out.read();
        out
    }

    fn read(&mut self) {
        self.spec = self.file.spec();
        self.missing = unnamed(&self.spec, &self.db, &self.placed);
    }

    /// An edit: one step of the window's own undo. What it gave.
    fn edit<T>(&mut self, how: impl FnOnce(&mut RulesFile) -> Result<T, String>) -> Result<T, String> {
        let mut file = self.file.clone();
        let done = how(&mut file);
        self.error = done.as_ref().err().cloned().unwrap_or_default();
        if done.is_ok() && file.save() != self.file.save() {
            self.was.push(std::mem::replace(&mut self.file, file));
            self.changed = true;
            self.read();
        }

        done
    }

    fn undo(&mut self) {
        if let Some(f) = self.was.pop() {
            self.file = f;
            self.changed = !self.was.is_empty();
            self.read();
        }
    }

    fn shown(&self) -> Option<&BcaType> {
        self.spec.types.iter().find(|t| Some(&t.name) == self.kind.as_ref())
    }

    /// The types, the file's first, and whether it has them.
    fn types(&self) -> Vec<(String, bool)> {
        let there = self.spec.types.iter().map(|t| (t.name.clone(), true));
        let others = TYPES.iter().filter(|k| !self.spec.types.iter().any(|t| t.name == k.0)).map(|k| (k.0.to_owned(), false));
        there.chain(others).collect()
    }
}

fn plural(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

impl TerrainTool {
    fn rules_draft(&mut self, e: &Editor) -> Result<Draft, String> {
        let battle = |d: &&MapDocument| !d.terry_frame.y_from_lf;
        let d = e.docs.find_as::<MapDocument>(self.shown).filter(battle).ok_or("no battle map shown")?;
        let (source, file) = self.areas.rules_file(e, d);
        let mut error = String::new();
        let file = file.unwrap_or_else(|| {
            error = "The file can't be read (see the log): these are the editor's own rules.".to_owned();
            own_rules(e, &d.db)
        });
        let mut out = Draft::new(d, source, file);
        out.changed = !error.is_empty();
        out.error = error;
        Ok(out)
    }

    pub(crate) fn open_rules(&mut self, e: &Editor) -> Result<String, String> {
        self.rules = RulesWindow { draft: Some(self.rules_draft(e)?), opens: true };
        Ok("battle area rules".to_owned())
    }

    /// Writes the draft as the projects' own rules.
    fn save_rules(&mut self, e: &Editor) -> Result<String, String> {
        let r = self.rules.draft.as_mut().ok_or("no rules are open")?;
        let path = project_file(e);
        let told = |err: std::io::Error| format!("{}: {err}", path.display());
        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            let part = path.with_extension("xml.part");
            std::fs::write(&part, r.file.save())?;
            std::fs::rename(&part, &path)
        };
        write().map_err(told)?;
        r.source = Source::Project(path.clone());
        r.changed = false;
        r.was.clear();
        self.areas.forget_rules();
        Ok(format!("battle area rules saved: {}", path.display()))
    }

    /// Adds what the map's settlement sets need to the draft.
    fn complete_rules(&mut self, e: &Editor) -> Result<String, String> {
        let r = self.rules.draft.as_mut().ok_or("no rules are open")?;
        let (db, sets, files) = (r.db.clone(), r.missing.clone(), e.files());
        let n = r.edit(|f| f.complete(&db, &|v| has_ambush(files.as_deref(), v), &sets))?;
        Ok(format!("{} added for {}", plural(n, "entry", "entries"), plural(sets.len(), "tile set", "tile sets")))
    }

    /// The Battle areas section's row: whose rules they are, and the button to their window.
    pub(super) fn draw_rules_row(&mut self, e: &mut Editor) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        let (source, file) = self.areas.rules_file(e, d);
        let missing = self.areas.unnamed(e, d);
        let (name, tip) = match &source {
            Source::Project(p) => ("the project's", p.display().to_string()),
            Source::Kit(p) => ("the Assembly Kit's", p.display().to_string()),
            Source::Own => ("the editor's own", "No bca_generation_spec.xml: worked out from the map's tile database".to_owned()),
        };
        styled::row("Rules", "What the generator makes of which tiles");
        let button = gui::button_width("Rules...");
        gui::align_text_to_frame_padding();
        gui::text(name);
        if gui::is_item_hovered() {
            gui::set_tooltip(&tip);
        }

        gui::same_line_at(gui::cursor_pos_x() + (gui::content_region_avail().x - button).max(0.0));
        let open = styled::wide_button(
            "Rules...",
            button,
            true,
            "Shows them, to edit: which tiles make each type of area, and what they are kept from",
        );
        let warn = |text: &str| {
            gui::push_style_color(gui::COL_TEXT, theme::v4(theme::warning()));
            gui::text_wrapped(&format!("{}  {text}", icons::TRIANGLE_ALERT));
            gui::pop_style_color(1);
        };
        if file.is_none() {
            warn("The file can't be read (see the log).");
        } else if !missing.is_empty() {
            warn(&format!("No areas are made of the settlements of {}: see Rules...", plural(missing.len(), "tile set", "tile sets")));
            if gui::is_item_hovered() {
                gui::set_tooltip(&missing.join("\n"));
            }
        }

        if open {
            let said = self.open_rules(e);
            if said.is_err() {
                crate::armies::Armies::say(e, said);
            }
        }
    }

    pub(super) fn draw_rules_window(&mut self, e: &mut Editor) {
        if std::mem::take(&mut self.rules.opens) {
            gui::open_popup(TITLE);
        }

        if self.rules.draft.is_none() {
            return;
        }

        gui::set_next_window_size(gui::v2(900.0, 640.0), gui::COND_APPEARING);
        let mut open = true;
        if !gui::begin_popup_modal(TITLE, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS) {
            return;
        }

        self.draw_rules_top(e);
        let footer = gui::frame_height_with_spacing() + gui::item_spacing().y * 2.0;
        if let Some(r) = &mut self.rules.draft {
            let height = -(footer + if r.error.is_empty() { 0.0 } else { gui::text_line_height_with_spacing() });
            if gui::begin_child("##rules_types", gui::v2(250.0, height), gui::CHILD_BORDERS, 0) {
                draw_types(r);
            }

            gui::end_child();
            gui::same_line();
            if gui::begin_child("##rules_type", gui::v2(0.0, height), 0, 0) {
                if r.kind.is_some() { draw_type(r) } else { draw_globals(r) }
            }

            gui::end_child();
            if !r.error.is_empty() {
                gui::text_colored(theme::error(), &r.error);
            }
        }

        gui::separator();
        let (undo, changed) = self.rules.draft.as_ref().map_or((false, false), |r| (!r.was.is_empty(), r.changed));
        if styled::wide_button(&format!("{}  Undo", icons::UNDO_2), 0.0, undo, "Undoes the last edit of these rules")
            && let Some(r) = &mut self.rules.draft
        {
            r.undo();
        }

        gui::same_line();
        self.draw_rules_restart(e);
        let save = format!("{}  Save", icons::SAVE);
        let w = gui::button_width("Close") + gui::button_width(&save) + gui::item_spacing().x;
        gui::same_line_at(gui::window_width() - w - gui::style_frame_padding().x * 2.0);
        let own = matches!(self.rules.draft.as_ref().map(|r| &r.source), Some(Source::Project(_)));
        let tip = format!("Writes the projects' own file, for every battle map edited in them:\n{}", project_file(e).display());
        if styled::primary_button(&save, 0.0, changed || !own, &tip) {
            let said = self.save_rules(e);
            if let Err(err) = &said
                && let Some(r) = &mut self.rules.draft
            {
                r.error.clone_from(err);
            }
            crate::armies::Armies::say(e, said);
        }

        gui::same_line();
        let tip = if changed { "Closes the window; what was edited since the last save is lost" } else { "Closes the window" };
        let escape = gui::is_key_pressed(gui::KEY_ESCAPE, false) && !gui::is_any_item_active() && !changed;
        if styled::wide_button("Close", 0.0, true, tip) || escape || !open {
            self.rules.draft = None;
            gui::close_current_popup();
        }

        gui::end_popup();
    }

    /// Whose rules they are, and the settlements they leave out.
    fn draw_rules_top(&mut self, e: &Editor) {
        let Some(r) = &self.rules.draft else { return };
        let (what, path) = match &r.source {
            Source::Project(p) => ("The project's own rules.", p.display().to_string()),
            Source::Kit(p) => {
                ("The Assembly Kit's rules. Saving makes the project's own from them; the kit's stay as they are.", p.display().to_string())
            }
            Source::Own => (
                "Nobody has a rules file: these are the editor's own, worked out from the map's tile database. Saving makes the project's file.",
                String::new(),
            ),
        };
        gui::text_wrapped(what);
        if !path.is_empty() {
            gui::text_disabled(&path);
        }

        if !r.missing.is_empty() {
            let sets = r.missing.join("\n");
            let n = plural(r.missing.len(), "tile set", "tile sets");
            let text = format!("{}  The settlements of {n} on this map make no areas", icons::TRIANGLE_ALERT);
            gui::align_text_to_frame_padding();
            gui::text_colored(theme::warning(), &text);
            if gui::is_item_hovered() {
                gui::set_tooltip(&sets);
            }

            gui::same_line();
            let tip =
                format!("Adds their tiles to the types that take settlements and ports, and keeps the others away from them:\n{sets}");
            if styled::wide_button(&format!("{}  Add them", icons::PLUS), 0.0, true, &tip) {
                // (An error is shown by the draft.)
                let _ = self.complete_rules(e);
            }
        }

        gui::spacing();
    }

    /// Starting again from the kit's rules, or from our own.
    fn draw_rules_restart(&mut self, e: &Editor) {
        let kit = kit_file(e);
        let tip = if kit.is_some() {
            "Puts the Assembly Kit's rules in the place of these (Undo brings them back)"
        } else {
            "No Assembly Kit has them"
        };
        let from_kit = styled::wide_button("Use the kit's", 0.0, kit.is_some(), tip);
        gui::same_line();
        let tip = "Puts rules worked out from the map's tile database in the place of these (Undo brings them back)";
        let from_own = styled::wide_button("Use the editor's own", 0.0, true, tip);
        let Some(r) = self.rules.draft.as_mut().filter(|_| from_kit || from_own) else { return };
        let db = r.db.clone();
        let _ = r.edit(|f| {
            *f = match kit.filter(|_| from_kit) {
                Some(p) => read_rules(&p)?,
                None => own_rules(e, &db),
            };
            Ok(())
        });
    }

    /// The window's edits from a script: on the open draft, else on one opened for it.
    pub(crate) fn rules_command(&mut self, e: &Editor, a: &[String]) -> Result<String, String> {
        const USAGE: &str = "usage: terrain_rules [show [<type>] | window | add|remove <type> <infield|restriction|deployment> <name>... | \
                             set <type> <attribute> <value> | global <attribute> <value> | zones <type> <category|none> | type <type> | \
                             complete | kit | own | undo | save | close]";
        if self.rules.draft.is_none() {
            self.rules.draft = Some(self.rules_draft(e)?);
        }

        let words: Vec<&str> = a.iter().map(String::as_str).collect();
        let list = |n: &str| match n {
            "infield" => Ok(List::Infield),
            "restriction" => Ok(List::Restriction),
            "deployment" => Ok(List::Deployment),
            _ => Err(USAGE.to_owned()),
        };
        match words[..] {
            ["window"] => {
                self.rules.opens = true;
                return Ok("the rules' window".to_owned());
            }
            ["save"] => return self.save_rules(e),
            ["complete"] => return self.complete_rules(e),
            ["close"] => {
                self.rules.draft = None;
                return Ok("closed".to_owned());
            }
            _ => {}
        }

        let r = self.rules.draft.as_mut().ok_or("no rules are open")?;
        let db = r.db.clone();
        match words[..] {
            [] | ["show"] => {
                let types = r.spec.types.iter().filter(|t| !t.infield.is_empty()).map(|t| format!("{} {}", t.name, t.infield.len()));
                let whose = match r.source {
                    Source::Project(_) => "the project's",
                    Source::Kit(_) => "the kit's",
                    Source::Own => "the editor's own",
                };
                let types = types.collect::<Vec<_>>().join(", ");
                Ok(format!("{whose}{}: {types}; unnamed: [{}]", if r.changed { ", edited" } else { "" }, r.missing.join(", ")))
            }
            ["show", kind] => Ok(LISTS.map(|(l, name, _)| format!("{name}: {}", r.file.words(kind, l).join(" "))).join("; ")),
            ["add", kind, l, _, ..] => {
                let l = list(l)?;
                r.edit(|f| f.add(kind, l, &a[3..])).map(|n| format!("{n} added"))
            }
            ["remove", kind, l, _, ..] => {
                let l = list(l)?;
                r.edit(|f| f.remove(kind, l, &a[3..])).map(|n| format!("{n} removed"))
            }
            ["set", kind, name, value] => {
                r.edit(|f| f.set(kind, matches!(name, "split" | "dual_config"), name, value)).map(|()| "set".to_owned())
            }
            ["global", name, value] => r.edit(|f| f.set_global(name, value)).map(|()| "set".to_owned()),
            ["zones", kind, category] => r.edit(|f| f.set_zones(kind, Some(category).filter(|c| *c != "none"))).map(|()| "set".to_owned()),
            ["type", kind] => r.edit(|f| f.add_type(kind, boundary_of(kind))).map(|()| "added".to_owned()),
            ["kit"] => {
                let p = kit_file(e).ok_or("no Assembly Kit has them")?;
                r.edit(|f| read_rules(&p).map(|k| *f = k)).map(|()| "the kit's rules".to_owned())
            }
            ["own"] => {
                let own = own_rules(e, &db);
                r.edit(|f| {
                    *f = own;
                    Ok(())
                })
                .map(|()| "the editor's own rules".to_owned())
            }
            ["undo"] => {
                r.undo();
                Ok("undone".to_owned())
            }
            _ => Err(USAGE.to_owned()),
        }
    }
}

fn boundary_of(kind: &str) -> i32 {
    TYPES.iter().find(|t| t.0 == kind).map_or(2, |t| t.1)
}

/// The types; "Whole map" first: what is for all of them.
fn draw_types(r: &mut Draft) {
    if gui::selectable("Whole map", r.kind.is_none(), 0) {
        r.kind = None;
    }

    gui::separator();
    for (name, there) in r.types() {
        let n = r.spec.types.iter().find(|t| t.name == name).map_or(0, |t| t.infield.len());
        gui::push_style_color(gui::COL_TEXT, theme::v4(if n > 0 { theme::text() } else { theme::dim() }));
        if gui::selectable(&name, r.kind.as_ref() == Some(&name), 0) {
            r.kind = Some(name.clone());
            r.filter.clear();
        }

        gui::pop_style_color(1);
        if gui::is_item_hovered() {
            let what = TYPES.iter().find(|t| t.0 == name).map_or("", |t| t.2);
            let how = match (there, n) {
                (false, _) => "Not in the file".to_owned(),
                (_, 0) => "Made on no tile: only by hand".to_owned(),
                _ => format!("Made on {}", plural(n, "entry", "entries")),
            };
            gui::set_tooltip(&if what.is_empty() { how } else { format!("{what}\n{how}") });
        }
    }
}

fn draw_globals(r: &mut Draft) {
    let s = &r.spec;
    let mut set = None;
    let mut border = s.map_border_for_outfield;
    let row = styled::row("Free border", "Cells along each edge of the map with no areas");
    gui::set_next_item_width(row.width);
    if gui::input_int("##border", &mut border) {
        set = Some(("map_border_for_outfield", border.max(0).to_string()));
    }

    let mut drop = s.delete_invalid;
    let tip = "An area with an error (no room to deploy, a tile it is kept from) is not made";
    if crate::rows::switch("Leave out wrong ones", tip, &mut drop) {
        set = Some(("delete_invalid", drop.to_string()));
    }

    let mut unused = !s.keep_unused;
    let tip = "An ambush is only fought where the no-go map allows land battles on all of an area's 8 x 8 cells: the areas without are not \
               made. The Assembly Kit's Terry makes them";
    if crate::rows::switch("Leave out unused ambushes", tip, &mut unused) {
        set = Some((KEEP_UNUSED, (!unused).to_string()));
    }

    for (label, name, v, tip) in [
        ("Least zone", "deployment_min_area", s.deployment_min_area, "A deployment zone smaller than this (square cells) is an error"),
        ("Coast's gap", "deployment_split_width", s.deployment_split_width, "The gap between the halves of a split zone (cells)"),
        ("Coarseness", "deployment_coarseness", s.deployment_coarseness, "How much the zones' outlines are simplified (cells)"),
    ] {
        let mut v = v;
        let row = styled::row(label, tip);
        gui::set_next_item_width(row.width);
        gui::slider_float(&format!("##{name}"), &mut v, 0.0, if name == "deployment_coarseness" { 0.5 } else { 8.0 }, "%.2f");
        // (One edit for a drag.)
        if gui::is_item_active() {
            SLIDING.with(|s| s.set(Some(v)));
        } else if gui::is_item_deactivated_after_edit()
            && let Some(v) = SLIDING.with(std::cell::Cell::take)
        {
            set = Some((name, format!("{}", (v * 100.0).round() / 100.0)));
        }
    }

    if let Some((name, value)) = set {
        let _ = r.edit(|f| f.set_global(name, &value));
    }
}

thread_local! {
    /// The value of the slider being dragged.
    static SLIDING: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

fn draw_type(r: &mut Draft) {
    let Some(kind) = r.kind.clone() else { return };
    gui::text(&kind);
    if let Some(what) = TYPES.iter().find(|t| t.0 == kind).map(|t| t.2) {
        gui::text_disabled(what);
    }

    let Some(t) = r.shown().cloned() else {
        gui::text_wrapped("The file doesn't have this type: none is made, by hand either.");
        if styled::wide_button(&format!("{}  Add the type", icons::PLUS), 0.0, true, "Adds it, made on no tile yet") {
            let _ = r.edit(|f| f.add_type(&kind, boundary_of(&kind)));
        }
        return;
    };

    let mut boundary = t.boundary;
    let row =
        styled::row("Region's margin", "How far past the area's 8 by 8 cells its region goes (cells): battles there are fought in it");
    gui::set_next_item_width(row.width);
    if gui::input_int("##boundary", &mut boundary) {
        let _ = r.edit(|f| f.set(&kind, false, "boundary", &boundary.clamp(0, 64).to_string()));
    }

    draw_zones(r, &kind, &t);
    gui::spacing();
    let deploys = t.deployment.is_some();
    if !deploys && r.list == List::Deployment {
        r.list = List::Infield;
    }
    let lists: Vec<_> = LISTS.iter().filter(|l| deploys || l.0 != List::Deployment).collect();
    let words = r.file.words(&kind, r.list);
    let labels: Vec<String> = lists.iter().map(|l| format!("{} ({})", l.1, r.file.words(&kind, l.0).len())).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let tips: Vec<&str> = lists.iter().map(|l| l.2).collect();
    let at = lists.iter().position(|l| l.0 == r.list);
    if let Some(i) = styled::segmented_tips("rules_lists", &labels, &tips, at, gui::content_region_avail().x) {
        r.list = lists[i].0;
        return;
    }

    gui::set_next_item_width(-1.0);
    let hint = format!("{}  search, or the name of a set, a tile or a variation to add", icons::SEARCH);
    gui::input_text("##rules_filter", Some(&hint), &mut r.filter, 160, 0);
    let filter = r.filter.trim().to_lowercase();
    let shown: Vec<&String> = words.iter().filter(|w| filter.is_empty() || w.to_lowercase().contains(&filter)).collect();
    let others: Vec<&String> = if filter.is_empty() {
        vec![]
    } else {
        r.names.iter().filter(|n| n.to_lowercase().contains(&filter) && !words.contains(n)).collect()
    };

    let (mut add, mut remove) = (None, None);
    let split = if others.is_empty() { 0.0 } else { (gui::content_region_avail().y - gui::text_line_height_with_spacing()) / 2.0 };
    if gui::begin_child("##rules_words", gui::v2(0.0, split), gui::CHILD_BORDERS, 0) {
        if shown.is_empty() {
            gui::text_disabled(if words.is_empty() { "Nothing: search to add tiles." } else { "None of the list's matches." });
        }
        gui::clipped(shown.len(), |i| {
            gui::push_id_int(i as i32);
            if styled::icon_button(icons::X, "remove", "Takes it out of the list") {
                remove = Some(shown[i].clone());
            }

            draw_word(r, shown[i]);
            gui::pop_id();
        });
    }

    gui::end_child();
    if !others.is_empty() {
        gui::text_disabled(&format!("Not in the list ({})", others.len()));
        if gui::begin_child("##rules_others", gui::v2(0.0, 0.0), gui::CHILD_BORDERS, 0) {
            gui::clipped(others.len(), |i| {
                gui::push_id_int(i as i32);
                if styled::icon_button(icons::PLUS, "add", "Adds it to the list") {
                    add = Some(others[i].clone());
                }

                draw_word(r, others[i]);
                gui::pop_id();
            });
        }

        gui::end_child();
    }

    let list = r.list;
    if let Some(w) = remove {
        let _ = r.edit(|f| f.remove(&kind, list, &[w]));
    } else if let Some(w) = add {
        let _ = r.edit(|f| f.add(&kind, list, &[w]));
    }
}

/// A list's entry, with how many of the map's tiles are of it.
fn draw_word(r: &Draft, word: &str) {
    let known = r.names.binary_search_by(|n| n.as_str().cmp(word)).is_ok();
    gui::same_line();
    gui::text_colored(if known { theme::text() } else { theme::dim() }, word);
    if gui::is_item_hovered() && !known {
        gui::set_tooltip("In no tile database of this map: it does nothing here");
    }

    if let Some(n) = r.counts.get(word) {
        gui::same_line();
        gui::text_disabled(&format!("{n} on this map"));
    }
}

/// The type's deployment zones.
fn draw_zones(r: &mut Draft, kind: &str, t: &BcaType) {
    let category = t.deployment.as_ref().map(|d| d.category.clone());
    let mut options = vec!["None".to_owned()];
    options.extend(CATEGORIES.map(str::to_owned));
    if let Some(c) = category.as_ref().filter(|c| !options.contains(c)) {
        options.push(c.clone());
    }

    let labels: Vec<&str> = options.iter().map(String::as_str).collect();
    let mut at = category.as_ref().and_then(|c| options.iter().position(|o| o == c)).unwrap_or(0) as i32;
    let tip = "The deployment zones made with it, and their category. None: the tile's own are used";
    if crate::rows::choice("Zones", tip, &mut at, &labels) {
        let to = usize::try_from(at).ok().filter(|&i| i > 0).and_then(|i| options.get(i)).cloned();
        let _ = r.edit(|f| f.set_zones(kind, to.as_deref()));
        return;
    }

    let Some(d) = &t.deployment else { return };
    let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
    let tip = "Each side's zone cut in two, with a gap between";
    if styled::toggle_chip("split", "In two halves", d.split, half, tip) {
        let _ = r.edit(|f| f.set(kind, true, "split", &(!d.split).to_string()));
    }

    gui::same_line();
    let tip = "A second configuration, with the sides the other way round";
    if styled::toggle_chip("dual_config", "Both ways", d.dual_config, half, tip) {
        let _ = r.edit(|f| f.set(kind, true, "dual_config", &(!d.dual_config).to_string()));
    }
}
