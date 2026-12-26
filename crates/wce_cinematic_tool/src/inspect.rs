//! The Inspector of the scene, as the Tile tool's: the selected item's properties in the shared Inspector panel (its rows, hints and
//! drags; a drag is one undo entry), game data from pickers. While a unit or an effect is placed, what every copy takes (the Create
//! panel's draft); a key selected on the timeline, its values.

use std::hash::{Hash, Hasher};

use wce_cinematic::scene::{Interp, Project, TrackContent, sanitize_key};
use wce_editor::editor::Editor;
use wce_editor::gui::{self, v2};
use wce_editor::icons;
use wce_editor_core::inspector::Inspector;

use crate::create::{Create, Making};
use crate::items::{self, SceneItem, vfx_of_mut};
use crate::pickers::picker_of;
use crate::scene_ui::{LANGUAGES, SceneUi, add_track, for_track, scene_doc};

/// What the rows changed: the field last changed (a drag's edits merge by it), a picked value (an entry of its own), a drag ended.
struct Rows<'a> {
    ins: &'a mut dyn Inspector,
    dragged: Option<String>,
    picked: Option<String>,
    ended: bool,
}

impl Rows<'_> {
    fn note(&mut self, field: &str, changed: bool) {
        if changed {
            self.dragged = Some(field.to_owned());
        }
        if self.ins.gesture_ended() {
            self.ended = true;
        }
    }
}

fn merge_key(item: SceneItem, field: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (item.encode(), field).hash(&mut h);
    h.finish() | 1
}

/// Applies what the rows did to the document.
fn commit(e: &mut Editor, item: SceneItem, q: Project, r: &Rows) {
    let Some(doc) = scene_doc(e) else { return };
    if let Some(name) = &r.picked {
        doc.push(name, q);
    } else if let Some(field) = &r.dragged {
        doc.push_merged(field, q, merge_key(item, field));
    }
    if r.ended {
        doc.end_gesture();
    }
}

/// The Inspector's contents for the scene; false when there is no scene (the Inspector says so itself).
pub fn inspect(e: &mut Editor, ins: &mut dyn Inspector, ui: &mut SceneUi, create: &mut Create) -> bool {
    let Some(p) = scene_doc(e).map(|d| d.project().clone()) else { return false };
    if create.making.is_some() {
        draft(e, ins, ui, create, &p);
        return true;
    }
    if ui.key_focus && ui.key.is_some() {
        ui.key_body(e);
        return true;
    }
    let Some(item) = items::primary(e).filter(|i| i.exists(&p)) else {
        gui::text_disabled("Nothing selected");
        if gui::is_item_hovered() {
            gui::set_tooltip("Select in the Scene panel, the viewport or the Layout; the Create panel adds units and effects");
        }
        return true;
    };
    let n = items::selected(e).len();
    gui::text(&item.describe(&p, |k| ui.lists.faction_name(k)));
    if n > 1 {
        gui::same_line();
        gui::text_disabled(&format!("(and {} more: the gizmo moves them all)", n - 1));
    }
    gui::separator();
    let doc = e.docs.of_tool("cinematic").unwrap_or_default();
    ins.begin(doc, item.encode());
    let mut q = p.clone();
    let mut r = Rows { ins, dragged: None, picked: None, ended: false };
    match item {
        SceneItem::Unit(id) => unit(e, &mut r, ui, create, &mut q, id),
        SceneItem::Army(i) => army(e, &mut r, ui, create, &mut q, i),
        SceneItem::Battle => battle(&mut r, ui, &mut q),
        SceneItem::Vfx { track, index } => vfx(e, &mut r, ui, &mut q, track, index),
        SceneItem::CameraKey { track, index } | SceneItem::CameraTarget { track, index } => camera_key(e, &mut r, ui, &mut q, track, index),
        SceneItem::Camera(track) => camera(e, &mut r, ui, create, &mut q, track),
    }
    commit(e, item, q, &r);
    true
}

/// A data field: its label in the Inspector's column, then a picker.
fn pick_row(ui: &mut SceneUi, label: &str, id: &str, shown: &str, list: &[crate::pickers::Item], tip: &str) -> Option<String> {
    pick_row_of(&mut ui.filters, label, id, shown, || list.into(), tip)
}

/// [`pick_row`] of a list put together only while it is open.
fn pick_row_of<'a>(
    filters: &mut crate::pickers::Filters,
    label: &str,
    id: &str,
    shown: &str,
    list: impl FnOnce() -> std::borrow::Cow<'a, [crate::pickers::Item]>,
    tip: &str,
) -> Option<String> {
    gui::row(label);
    if gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }
    let k = picker_of(filters, id, shown, list, -1.0);
    if gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }
    k
}

fn unit(e: &mut Editor, r: &mut Rows, ui: &mut SceneUi, create: &mut Create, q: &mut Project, id: u32) {
    let Some(ix) = q.units.iter().position(|u| u.id == id) else { return };
    let faction = q.armies.get(q.units[ix].army).map(|a| a.faction.clone()).unwrap_or_default();
    // The unit's card beside its kind's name.
    if let Some(card) = ui.lists.card(&q.units[ix].unit, &faction)
        && let Some(img) = create.card(e, &card)
    {
        let h = 72.0;
        gui::image(img.id, v2(h * img.w as f32 / img.h.max(1) as f32, h));
        gui::same_line();
    }
    gui::begin_group();
    gui::text(&ui.lists.unit_name(&q.units[ix].unit));
    gui::text_disabled(&q.units[ix].unit);
    if let Some(m) = ui.lists.men.get(&q.units[ix].unit) {
        gui::text_disabled(&format!("{m} men at the largest unit size"));
    }
    gui::end_group();

    let armies: Vec<String> =
        q.armies.iter().enumerate().map(|(i, a)| format!("{}: {}", i + 1, ui.lists.faction_name(&a.faction))).collect();
    let u = &mut q.units[ix];
    let c = r.ins.edit_string("name", "Name", &mut u.name);
    r.note("name", c);
    let lists = ui.lists.clone();
    if let Some(k) = pick_row(ui, "Unit", "unitkind", &lists.unit_name(&u.unit), &lists.units, "Which of the game's units it is") {
        u.unit = k;
        r.picked = Some("unit kind".into());
    }
    let mut a = u.army as i32;
    r.ins.hint("The army it fights in");
    if r.ins.edit_choice("army", "Army", &mut a, &armies) {
        u.army = a.max(0) as usize;
        r.picked = Some("unit army".into());
    }
    r.ins.hint("Where it stands when the battle starts, metres (move it with the gizmo or in the Layout)");
    let c = r.ins.edit_float2("start", "Start", &mut u.start, 0.5);
    r.note("start", c);
    let mut deg = u.facing.to_degrees();
    r.ins.hint("Where it faces at the start, degrees (0: north)");
    if r.ins.edit_slider("facing", "Facing", &mut deg, -180.0, 180.0) {
        u.facing = deg.to_radians();
        r.note("facing", true);
    } else {
        r.note("facing", false);
    }
    let mut men = i64::from(u.men);
    r.ins.hint("Men in a movie; a battle starts it with this many (kill_number_of_men)");
    let c = r.ins.edit_int_slider("men", "Men", &mut men, 1, 1000);
    u.men = men.clamp(1, 10_000) as u32;
    r.note("men", c);
    r.ins.hint("The formation's width, metres");
    let c = r.ins.edit_float("width", "Width", &mut u.width, 0.5, 2.0, 1000.0);
    r.note("width", c);
    let c = r.ins.edit_bool("general", "General", &mut u.general);
    r.note("general", c);

    // Who is drawn: its men and their command group, or one character in its place (a movie's; a battle has the unit).
    let group = ui.catalog.as_ref().and_then(|c| c.command_of(&u.unit)).map(|g| {
        g.men()
            .map(|k| {
                let kind = ui.catalog.as_ref().and_then(|c| c.personalities.get(k)).map_or("", |p| p.kind.as_str());
                (format!("{}{k}", wce_cinematic::scene::CHARACTER_PERSONALITY), crate::pickers::personality_kind(kind).to_owned())
            })
            .collect::<Vec<_>>()
    });
    if u.character.is_empty() && u.men > 1 {
        let tip = match &group {
            Some(men) => {
                format!("Its {} at their places in a movie", men.iter().map(|(_, k)| k.to_lowercase()).collect::<Vec<_>>().join(", "))
            }
            None => "Its officers at their places in a movie (this unit has none)".to_owned(),
        };
        r.ins.hint(&tip);
        let c = r.ins.edit_bool("command", "Command group", &mut u.command);
        r.note("command", c);
        // Each of its men on or off (a unit without its standard bearer); numbered where a kind repeats.
        if u.command
            && let Some(men) = &group
            && men.len() > 1
        {
            let names: Vec<String> = men
                .iter()
                .enumerate()
                .map(|(i, (_, kind))| {
                    let same = men.iter().filter(|(_, k)| k == kind).count();
                    let nth = men[..=i].iter().filter(|(_, k)| k == kind).count();
                    if same > 1 { format!("{kind} {nth}") } else { kind.clone() }
                })
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut on: Vec<bool> = (0..men.len()).map(|i| !u.command_hidden.contains(&(i as u32))).collect();
            r.ins.hint("Which of the command group are drawn in a movie (a battle has the game's)");
            if r.ins.edit_checks("commandmen", "Its men", &refs, &mut on) {
                u.command_hidden = (0..men.len() as u32).filter(|&i| !on[i as usize]).collect();
                r.picked = Some("command group men".into());
            }
        }
    }
    // The unit's own command group first, then everyone.
    let characters = || {
        let own = group.unwrap_or_default().into_iter();
        let own = own.map(|(key, kind)| crate::pickers::Item { name: format!("{kind} of this unit"), key });
        own.chain(ui.characters.iter().cloned()).collect()
    };
    let shown = crate::pickers::character_name(ui.catalog.as_deref(), &u.character);
    if let Some(k) = pick_row_of(
        &mut ui.filters,
        "Character",
        "character",
        &shown,
        characters,
        "One character alone in its place in a movie, on its mount; a battle has the unit",
    ) {
        u.character = k;
        r.picked = Some("unit character".into());
    }

    // Its part in the clip shown: keys at the playhead.
    let (clip, t) = (ui.clip, ui.time);
    if let Some(c) = clip.and_then(|c| q.clip(c)).cloned() {
        r.ins.section(&format!("In {} at {t:.2} s", c.name));
        let track = c.tracks.iter().find(|tr| matches!(&tr.content, TrackContent::Unit { unit, .. } if *unit == id)).map(|t| t.id);
        let keys = c
            .tracks
            .iter()
            .find_map(|tr| match &tr.content {
                TrackContent::Unit { unit, path, actions, .. } if *unit == id => Some((path.len(), actions.len())),
                _ => None,
            })
            .unwrap_or((0, 0));
        r.ins.text("keys", "Keys", &format!("{} on its path, {} animations", keys.0, keys.1));
        let at = scene_doc(e).and_then(|d| d.view.placed.get(&id).copied()).map_or(q.units[ix].start, |(p, _)| p);
        r.ins.hint("A path key here, where it stands now: then move it with the gizmo to key where it goes");
        if r.ins.button("keyhere", &format!("{}  Key its place here", icons::CROSSHAIR), true) {
            let tid = track.or_else(|| add_track(q, c.id, "Unit", Some(id), ""));
            if let Some(tid) = tid {
                for_track(q, c.id, tid, |tr| {
                    if let TrackContent::Unit { path, .. } = &mut tr.content {
                        path.retain(|k| (k.t - t).abs() > 1e-6);
                        path.push(wce_cinematic::scene::PathKey {
                            t,
                            position: at,
                            interp: Interp::Linear,
                            gait: None,
                            no_transition: false,
                        });
                    }
                });
            }
            r.picked = Some("path key".into());
        }
        if let Some(slot) = pick_row_of(
            &mut ui.filters,
            "Animate",
            "animhere",
            "Play an animation here...",
            || crate::pickers::slot_items(ui.slots.get(&*q.units[ix].slots_key()).map(|s| s.as_slice())).into(),
            "The whole unit plays it from the playhead, as long as the animation is (a section on its Animation row); in a battle only \
             a taunt plays",
        ) {
            let length = ui.section_length(&q.units[ix], "actions", &slot);
            let tid = track.or_else(|| add_track(q, c.id, "Unit", Some(id), ""));
            if let Some(tid) = tid {
                for_track(q, c.id, tid, |tr| {
                    if let TrackContent::Unit { actions, .. } = &mut tr.content {
                        actions.retain(|k| (k.t - t).abs() > 1e-6);
                        actions.push(wce_cinematic::scene::ActionKey::new(t, &slot, length));
                    }
                });
            }
            r.picked = Some("animation key".into());
        }
    }
    r.ins.section("");
    if r.ins.button("dup", &format!("{}  Duplicate", icons::COPY), true) {
        ui.request_duplicate = true;
    }
    if r.ins.button("del", &format!("{}  Delete", icons::TRASH_2), true) {
        ui.request_delete = true;
    }
}

fn army(_e: &mut Editor, r: &mut Rows, ui: &mut SceneUi, create: &mut Create, q: &mut Project, i: usize) {
    let lists = ui.lists.clone();
    let units = q.units.iter().filter(|u| u.army == i).count();
    let Some(a) = q.armies.get_mut(i) else { return };
    if let Some(k) = pick_row(
        ui,
        "Faction",
        "armyfaction",
        &lists.faction_name(&a.faction),
        &lists.factions,
        "The faction it fights as (its units, colours and banners)",
    ) {
        a.faction = k;
        r.picked = Some("army faction".into());
    }
    let mut side = a.alliance.min(3) as i32;
    r.ins.hint("Armies of one side fight together");
    if r.ins.edit_choice("side", "Side", &mut side, &["Side 1".into(), "Side 2".into(), "Side 3".into(), "Side 4".into()]) {
        a.alliance = side.max(0) as u32;
        r.picked = Some("army side".into());
    }
    let mut player = a.player;
    r.ins.hint("The army the player commands (one)");
    if r.ins.edit_bool("player", "Player's", &mut player) && player {
        for (k, x) in q.armies.iter_mut().enumerate() {
            x.player = k == i;
        }
        r.picked = Some("player army".into());
    }
    let Some(a) = q.armies.get_mut(i) else { return };
    r.ins.section("Deployment zone");
    r.ins.hint("Its centre, metres (move it with the gizmo)");
    let c = r.ins.edit_float2("zone", "Centre", &mut a.deployment_centre, 1.0);
    r.note("zone", c);
    r.ins.hint("Its width and depth, metres");
    let c = r.ins.edit_float2("zonesize", "Size", &mut a.deployment_size, 1.0);
    r.note("zonesize", c);
    let mut deg = a.deployment_orientation.to_degrees();
    if r.ins.edit_slider("zonefacing", "Facing", &mut deg, -180.0, 180.0) {
        a.deployment_orientation = deg.to_radians();
        r.note("zonefacing", true);
    } else {
        r.note("zonefacing", false);
    }
    r.ins.section("");
    r.ins.text("units", "Units", &units.to_string());
    r.ins.hint("The Create panel's units, this army's faction's first: click one, then where it stands");
    if r.ins.button("placeunits", &format!("{}  Place units...", icons::PLUS), true) {
        create.draft.army = i;
        create.category = 0;
        gui::set_window_focus("Create");
    }
    r.ins.hint("Deletes the army and its units");
    if r.ins.button("delarmy", &format!("{}  Delete army", icons::TRASH_2), q.armies.len() > 1) {
        ui.request_delete = true;
    }
}

fn battle(r: &mut Rows, ui: &mut SceneUi, q: &mut Project) {
    let lists = ui.lists.clone();
    let lang = ui.lang().to_owned();
    r.ins.hint("The battle's key: its script folder and its menu entry");
    let mut key = q.battle.key.clone();
    if r.ins.edit_string("key", "Key", &mut key) {
        q.battle.key = sanitize_key(&key);
        r.note("key", true);
    } else {
        r.note("key", false);
    }
    for (field, label, id) in [("title", "Title", q.battle.title_text.clone()), ("desc", "Description", q.battle.description_text.clone())]
    {
        let mut v = q.texts.get(&id).and_then(|t| t.get(&lang)).cloned().unwrap_or_default();
        r.ins.hint(&format!("The Historical Battles menu's {} ({lang})", label.to_lowercase()));
        if r.ins.edit_string(field, label, &mut v) {
            q.texts.entry(id).or_default().insert(lang.clone(), v);
            r.note(field, true);
        } else {
            r.note(field, false);
        }
    }
    r.ins.section("Where");
    let kinds = ["A whole battle map".to_owned(), "A place on a campaign map".to_owned(), "One battle tile".to_owned()];
    let mut kind = if !q.map.tile.is_empty() {
        2
    } else if q.map.whole_map {
        0
    } else {
        1
    };
    r.ins.hint("A whole battle map (as vanilla's historical battles, made in TEd), a place on a campaign map, or one battle tile alone");
    if r.ins.edit_choice("where", "Fought on", &mut kind, &kinds) {
        q.map.whole_map = kind == 0;
        q.map.tile = if kind == 2 { lists.battle_tiles.first().map(|t| t.key.clone()).unwrap_or_default() } else { String::new() };
        r.picked = Some("battle ground".into());
    }
    if q.map.tile.is_empty() {
        let tip = if q.map.whole_map { "The battle map it is fought on, whole" } else { "The map whose battle tiles it is fought on" };
        if let Some(k) = pick_row(ui, "Battle map", "map", &q.map.campaign_map, &lists.battle_maps, tip) {
            q.map.campaign_map = k;
            r.picked = Some("battle map".into());
        }
        if !q.map.whole_map {
            r.ins.hint("Where on that map, 0 to 1 across and down");
            let c = r.ins.edit_float2("mappos", "Map position", &mut q.map.position, 0.0005);
            q.map.position = q.map.position.map(|v| v.clamp(0.0, 1.0));
            r.note("mappos", c);
            r.ins.hint("A picture of the map's heights: click where the battle is");
            if r.ins.button("mappick", &format!("{}  Pick on the map...", icons::MAP), true) {
                ui.map_pick.open(q.map.position);
            }
        }
    } else {
        let shown = q.map.tile.trim_start_matches("terrain/tiles/battle/").replace('/', " / ");
        if let Some(k) = pick_row(
            ui,
            "Battle tile",
            "tile",
            &shown,
            &lists.battle_tiles,
            "The game's battle tile it is fought on (type to search: plains, 8x8, river...)",
        ) {
            q.map.tile = k;
            r.picked = Some("battle tile".into());
        }
    }
    r.ins.hint("The battlefield's side, metres");
    let c = r.ins.edit_float("area", "Playable area", &mut q.map.playable_area, 10.0, 200.0, 10_000.0);
    r.note("area", c);
    r.ins.section("When");
    let shown = q.battle.environment.replace('\\', "/").to_lowercase();
    let shown = shown.rsplit('/').next().unwrap_or("").trim_end_matches(".environment").to_owned();
    if let Some(k) = pick_row(
        ui,
        "Weather",
        "env",
        if shown.is_empty() { "Pick a weather" } else { &shown },
        &lists.environments,
        "The sky, light and fog at the start (Weather keys change it in a clip)",
    ) {
        q.battle.environment = k;
        r.picked = Some("weather".into());
    }
    for (field, label, v, options) in [
        ("season", "Season", &mut q.battle.season, &["Spring", "Summer", "Autumn", "Winter"][..]),
        ("tod", "Time of day", &mut q.battle.time_of_day, &["day", "night"][..]),
        ("precip", "Rain / snow", &mut q.battle.precipitation, &["dry", "rain", "snow"][..]),
    ] {
        let choices: Vec<String> = options.iter().map(|s| (*s).to_owned()).collect();
        let mut k = options.iter().position(|o| o.eq_ignore_ascii_case(v)).map_or(0, |k| k as i32);
        if r.ins.edit_choice(field, label, &mut k, &choices) {
            *v = options[k.max(0) as usize].to_owned();
            r.picked = Some(label.to_lowercase());
        }
    }
    let mut year = i64::from(q.battle.year);
    let c = r.ins.edit_int("year", "Year", &mut year, 0.2);
    q.battle.year = year as i32;
    r.note("year", c);
    r.ins.section("Menu");
    let mut menu = [q.battle.menu_position[0] as f32, q.battle.menu_position[1] as f32];
    r.ins.hint("Where it sits on the Historical Battles map, pixels");
    let c = r.ins.edit_float2("menu", "Menu position", &mut menu, 1.0);
    q.battle.menu_position = [menu[0].clamp(0.0, 4096.0) as i32, menu[1].clamp(0.0, 4096.0) as i32];
    r.note("menu", c);
    if r.ins.open_section("Texts##texts") {
        let mut current = LANGUAGES.iter().position(|l| *l == lang).unwrap_or(0) as i32;
        let langs: Vec<String> = LANGUAGES.iter().map(|s| (*s).to_owned()).collect();
        r.ins.hint("The language edited here and on keys, and the one the exports write (English stands in)");
        if r.ins.edit_choice("lang", "Language", &mut current, &langs) {
            ui.language = LANGUAGES[current.max(0) as usize].to_owned();
        }
        let ids: Vec<String> = q.texts.keys().cloned().collect();
        for id in ids {
            let mut v = q.texts.get(&id).and_then(|t| t.get(&lang)).cloned().unwrap_or_default();
            if let Some(en) = q.texts.get(&id).and_then(|t| t.get("en")).filter(|_| lang != "en") {
                r.ins.hint(en);
            }
            if r.ins.edit_string(&format!("text.{id}"), &id, &mut v) {
                q.texts.entry(id.clone()).or_default().insert(lang.clone(), v);
                r.note(&format!("text.{id}"), true);
            } else {
                r.note(&format!("text.{id}"), false);
            }
        }
    }
}

fn vfx(_e: &mut Editor, r: &mut Rows, ui: &mut SceneUi, q: &mut Project, track: u32, index: usize) {
    let lists = ui.lists.clone();
    let Some(v) = vfx_of_mut(q, track, index) else { return };
    if let Some(k) = pick_row(
        ui,
        "Effect",
        "vfxkind",
        if v.vfx.is_empty() { "Pick an effect" } else { &v.vfx },
        &lists.vfx,
        "A visual effect of the game's vfx folder",
    ) {
        v.vfx = k;
        r.picked = Some("effect".into());
    }
    let (mut s, mut en) = (v.start as f32, v.end as f32);
    r.ins.hint("When it starts in the clip, seconds");
    let c = r.ins.edit_float("start", "Start", &mut s, 0.01, 0.0, 3600.0);
    r.note("start", c);
    r.ins.hint("When it stops, seconds");
    let c2 = r.ins.edit_float("end", "End", &mut en, 0.01, 0.0, 3600.0);
    r.note("end", c2);
    (v.start, v.end) = (f64::from(s), f64::from(en.max(s)));
    r.ins.hint("Where, metres (move it with the gizmo)");
    let c = r.ins.edit_float3("pos", "Position", &mut v.position, 0.5);
    r.note("pos", c);
    let mut deg = v.rotation_y.to_degrees();
    if r.ins.edit_slider("turn", "Turn", &mut deg, -180.0, 180.0) {
        v.rotation_y = deg.to_radians();
        r.note("turn", true);
    } else {
        r.note("turn", false);
    }
    let c = r.ins.edit_float("scale", "Scale", &mut v.scale, 0.01, 0.01, 100.0);
    r.note("scale", c);
    r.ins.section("");
    if r.ins.button("dup", &format!("{}  Duplicate", icons::COPY), true) {
        ui.request_duplicate = true;
    }
    if r.ins.button("del", &format!("{}  Delete", icons::TRASH_2), true) {
        ui.request_delete = true;
    }
}

/// Focal length (mm) of a vertical field of view (degrees), on a full-frame sensor (24 mm high), as Unreal's cine cameras give it.
pub fn focal_length(fov: f32) -> f32 {
    12.0 / (fov.to_radians() * 0.5).tan().max(1e-4)
}

pub fn fov_of_focal_length(mm: f32) -> f32 {
    (2.0 * (12.0 / mm.max(1.0)).atan()).to_degrees()
}

/// A camera: its name, its look-at, its lens and where it is at the playhead (an edit keys only the channel it changes: moving it
/// never turns it), whether it is live, and what to do with it.
fn camera(e: &mut Editor, r: &mut Rows, ui: &mut SceneUi, create: &mut Create, q: &mut Project, track: u32) {
    use wce_cinematic::camera::LookAt;
    let t = ui.time;
    let Some(clip) = q.clips.iter().find(|c| c.tracks.iter().any(|tr| tr.id == track)).cloned() else { return };
    let live = wce_cinematic::eval::live_camera(&clip, t) == Some(track);
    let frame = wce_cinematic::eval::evaluate(q, &clip, &ui.speeds, t);
    let units: Vec<(u32, String)> = q.units.iter().map(|u| (u.id, u.name.clone())).collect();
    let Some(tr) = q.clips.iter_mut().flat_map(|c| &mut c.tracks).find(|tr| tr.id == track) else { return };
    r.ins.hint("What the Scene panel and the Camera Cuts call it");
    let c = r.ins.edit_string("name", "Name", &mut tr.name);
    r.note("name", c);
    let TrackContent::Camera(rig) = &mut tr.content else { return };
    r.ins.text("live", "Shown", if live { "Live at the playhead" } else { "Not live at the playhead: cut to it to show it" });
    r.ins.text(
        "keys",
        "Keys",
        &format!(
            "{} location, {} rotation, {} lens, {} depth of field",
            rig.location.len(),
            rig.rotation.len(),
            rig.lens.len(),
            rig.dof.len()
        ),
    );
    // What it looks at: its own rotation, a point, or a unit.
    let mut names = vec!["Nothing (its rotation keys)".to_owned(), "A point".to_owned()];
    names.extend(units.iter().map(|(_, n)| format!("Unit: {n}")));
    let mut at = match rig.look_at {
        None => 0,
        Some(LookAt::Point(_)) => 1,
        Some(LookAt::Unit(id)) => units.iter().position(|(u, _)| *u == id).map_or(0, |i| i as i32 + 2),
    };
    r.ins.hint("Look at: the camera keeps aiming at a point (moved by the gizmo) or a unit, whatever its rotation keys say");
    if r.ins.edit_choice("lookat", "Look at", &mut at, &names) {
        rig.look_at = match at {
            0 => None,
            1 => {
                let now = frame.cameras.iter().find(|(id, _)| *id == track).map(|(_, c)| c.target);
                Some(LookAt::Point(now.unwrap_or([0.0; 3])))
            }
            n => units.get(n as usize - 2).map(|(id, _)| LookAt::Unit(*id)),
        };
        r.picked = Some("camera look at".into());
    }
    let Some(now) = frame.cameras.iter().find(|(id, _)| *id == track).map(|(_, c)| c.clone()) else {
        r.ins.hint("Key this view into it (below) to place it");
        camera_buttons(r, ui, create, track, live);
        return;
    };
    // Edits at the playhead: into the key there, else a new key, of the one channel edited.
    let (mut pos, mut fov) = (now.position, now.fov);
    let mut rot = [now.rotation[0], now.rotation[1]];
    let mut mm = focal_length(fov);
    r.ins.section("At the playhead");
    r.ins.hint("Focal length, mm (a full-frame camera's: 24 mm wide angle, 50 mm normal, 135 mm telephoto): keys the Lens");
    let c_mm = r.ins.edit_float("mm", "Focal length", &mut mm, 0.5, 8.0, 600.0);
    r.note("mm", c_mm);
    if c_mm {
        fov = fov_of_focal_length(mm);
    }
    r.ins.hint("Vertical field of view, degrees (the battle's move_to takes it): keys the Lens");
    let c_fov = r.ins.edit_slider("fov", "Field of view", &mut fov, 2.0, 120.0);
    r.note("fov", c_fov);
    r.ins.hint("Where it is, metres (or move it with the gizmo): keys the Location only, it doesn't turn");
    let c_pos = r.ins.edit_float3("pos", "Location", &mut pos, 0.5);
    r.note("pos", c_pos);
    let aimed = rig.look_at.is_some();
    r.ins.hint(if aimed {
        "Yaw and pitch, degrees: its look-at aims it now"
    } else {
        "Yaw (0 looks along +z, 90 along +x) and pitch (up), degrees (or turn it with the gizmo): keys the Rotation only"
    });
    let c_rot = !aimed && r.ins.edit_float2("rot", "Rotation", &mut rot, 0.5);
    r.note("rot", c_rot);
    if c_mm || c_fov {
        rig.set_fov(t, fov, Interp::Smooth);
    }
    if c_pos {
        rig.set_location(t, pos, Interp::Smooth);
    }
    if c_rot {
        rig.set_rotation(t, [rot[0], rot[1], now.rotation[2]], Interp::Smooth);
    }

    // Depth of field (user, 2026-12-09: on the camera, as its lens): the game's change_depth_of_field values, keyed at the playhead.
    r.ins.section("Depth of field");
    let reach = (0..3).map(|i| (now.target[i] - now.position[i]).powi(2)).sum::<f32>().sqrt();
    let mut on = !rig.dof.is_empty();
    r.ins.hint("Blur what is nearer or further than the focus (the battle's cam:change_depth_of_field); off: no keys, no blur");
    let c_on = r.ins.edit_bool("dof_on", "Depth of field", &mut on);
    r.note("dof_on", c_on);
    if c_on {
        if on {
            // Focused where it looks (its look-at), a few metres sharp each side, most of the blur.
            let focus = if aimed { reach } else { 30.0 };
            let d = wce_cinematic::eval::DofState { focus_distance: focus, focal_length: (focus * 0.25).max(2.0), blur_size: 0.8 };
            rig.set_dof(t, &d, Interp::Smooth);
        } else {
            rig.dof.clear();
        }
    }
    if on && e.renderer.as_ref().is_some_and(|r| !r.settings.depth_of_field) {
        r.ins.text("dof_off", "", "The graphics options have depth of field off (gfx_depth_of_field 0): no blur here, nor in the game");
    }
    if let Some(mut d) = rig.dof_at(t) {
        r.ins.hint("How far from the camera it is sharp, metres (the game caps it at 500)");
        let c1 = r.ins.edit_float("dof_focus", "Focus distance", &mut d.focus_distance, 0.25, 0.0, 500.0);
        r.note("dof_focus", c1);
        r.ins.hint("Metres before and after the focus over which it blurs: small, a thin sharp slice; large, nearly all sharp");
        let c2 = r.ins.edit_float("dof_range", "Sharp zone", &mut d.focal_length, 0.1, 0.1, 1000.0);
        r.note("dof_range", c2);
        r.ins.hint("How much blur is mixed in out of focus: 0 none, 1 all (above 1 the game's shader overshoots: halos)");
        let c3 = r.ins.edit_slider("dof_blur", "Blur", &mut d.blur_size, 0.0, 1.5);
        r.note("dof_blur", c3);
        let focus_look = aimed
            && r.ins.button(
                "dof_look",
                &format!("{}  Focus on what it looks at ({reach:.1} m)", icons::FOCUS),
                (d.focus_distance - reach).abs() > 0.05,
            );
        if focus_look {
            d.focus_distance = reach;
            r.picked = Some("camera focus".into());
        }
        if c1 || c2 || c3 || focus_look {
            rig.set_dof(t, &d, Interp::Smooth);
        }
    }
    camera_buttons(r, ui, create, track, live);
}

fn camera_buttons(r: &mut Rows, ui: &mut SceneUi, create: &mut Create, track: u32, live: bool) {
    r.ins.section("");
    let piloting = ui.pilot == Some(track);
    let look = if piloting { format!("{}  Stop looking through it", icons::EYE_OFF) } else { format!("{}  Look through it", icons::EYE) };
    r.ins.hint("The viewport becomes this camera: fly it, then K (or Key this view) keys where it is");
    if r.ins.button("look", &look, true) {
        ui.set_view(if piloting { crate::scene_ui::ViewMode::Free } else { crate::scene_ui::ViewMode::Camera(track) });
    }
    r.ins.hint("Keys the viewport's view into this camera at the playhead (location, rotation and lens)");
    if r.ins.button("keyview", &format!("{}  Key this view into it", icons::CAMERA), true) {
        create.requests.push(crate::create::CreateRequest::KeyView);
    }
    r.ins.hint("From the playhead on the clip shows this camera (a Camera Cuts key)");
    if r.ins.button("cut", &format!("{}  Cut to it here", icons::SCISSORS), !live) {
        ui.request_cut = Some(track);
    }
    if r.ins.button("del", &format!("{}  Delete camera", icons::TRASH_2), true) {
        ui.request_delete = true;
    }
}

/// A camera's location key: its time and place, how it goes on, the way to the next key.
fn camera_key(e: &mut Editor, r: &mut Rows, ui: &mut SceneUi, q: &mut Project, track: u32, index: usize) {
    let Some(rig) = items::rig_of(q, track).cloned() else { return };
    let Some(key) = rig.location.get(index).cloned() else { return };
    let Some(k) = items::camera_key_of_mut(q, track, index) else { return };
    let mut t = k.t as f32;
    r.ins.hint("When the camera is here, seconds (its other channels keep their keys)");
    let c = r.ins.edit_float("t", "Time", &mut t, 0.01, 0.0, 3600.0);
    k.t = f64::from(t);
    r.note("t", c);
    r.ins.hint("Where the camera is, metres (or move it with the gizmo): its rotation is keyed apart");
    let c = r.ins.edit_float3("pos", "Location", &mut k.value, 0.5);
    r.note("pos", c);
    let names: Vec<String> = ["Step", "Linear", "Smooth"].iter().map(|s| (*s).to_owned()).collect();
    let mut i = match k.interp {
        Interp::Step => 0,
        Interp::Linear => 1,
        _ => 2,
    };
    r.ins.hint("How it goes to the next location key");
    if r.ins.edit_choice("interp", "To the next", &mut i, &names) {
        k.interp = [Interp::Step, Interp::Linear, Interp::Smooth][i.clamp(0, 2) as usize];
        r.picked = Some("camera key interpolation".into());
    }
    // The way to the next key: its time and the speed it makes (both move every later key of the camera, every channel).
    if let Some(next) = rig.location.get(index + 1).cloned() {
        r.ins.section("To the next key");
        let dist = (0..3).map(|i| (next.value[i] - key.value[i]).powi(2)).sum::<f32>().sqrt();
        let mut dur = (next.t - key.t) as f32;
        r.ins.hint("Seconds to the next location key (the camera's later keys move with it)");
        let c1 = r.ins.edit_float("dur", "Duration", &mut dur, 0.01, 0.05, 600.0);
        r.note("dur", c1);
        let mut speed = if dur > 0.0 { dist / dur } else { 0.0 };
        r.ins.hint(&format!("Metres a second over the {dist:.0} m to the next key (sets the duration)"));
        let c2 = r.ins.edit_float("speed", "Speed", &mut speed, 0.1, 0.1, 1000.0);
        r.note("speed", c2);
        let new_dur = if c2 && speed > 0.0 { dist / speed } else { dur };
        if (c1 || c2) && (f64::from(new_dur) - (next.t - key.t)).abs() > 1e-4 {
            let shift = f64::from(new_dur.max(0.05)) - (next.t - key.t);
            if let Some(rig) = items::rig_of_mut(q, track) {
                let after = key.t + 1e-3;
                rig.location.iter_mut().filter(|k| k.t > after).for_each(|k| k.t += shift);
                rig.rotation.iter_mut().filter(|k| k.t > after).for_each(|k| k.t += shift);
                rig.lens.iter_mut().filter(|k| k.t > after).for_each(|k| k.t += shift);
                rig.dof.iter_mut().filter(|k| k.t > after).for_each(|k| k.t += shift);
            }
        }
        r.ins.hint("A key halfway to the next, where the camera passes then (location and rotation)");
        if r.ins.button("insert", &format!("{}  Insert a key after", icons::PLUS), true) {
            let mid = (key.t + next.t) * 0.5;
            if let Some(v) = rig.view_at(mid, None)
                && let Some(rig) = items::rig_of_mut(q, track)
            {
                rig.set_location(mid, v.position, key.interp);
                rig.set_rotation(mid, v.rotation, key.interp);
                r.picked = Some("insert camera key".into());
            }
        }
        r.ins.hint("A rotation key here looking towards the next location key");
        if r.ins.button("along", &format!("{}  Look along the path", icons::ROUTE), true) {
            if let Some([yaw, pitch]) = wce_cinematic::camera::aim(key.value, next.value)
                && let Some(rig) = items::rig_of_mut(q, track)
            {
                let roll = rig.rotation_at(key.t)[2];
                rig.set_rotation(key.t, [yaw, pitch, roll], Interp::Smooth);
            }
            r.picked = Some("camera look along".into());
        }
    }
    r.ins.section("");
    r.ins.hint("The viewport sees what the camera sees at this key (then fly free from there and key again)");
    if r.ins.button("lookthrough", &format!("{}  Look through it", icons::CAMERA), true)
        && let Some(v) = rig.view_at(key.t, None)
    {
        let units = e.scene.game_units.max(1e-3);
        let cam = crate::preview::camera_of(&v, units);
        ui.set_view(crate::scene_ui::ViewMode::Free);
        ui.time = key.t;
        e.viewport.controller().set_camera(&cam);
        e.viewport.controller().lens_mut().fov_y = cam.fov_y;
    }
    r.ins.hint("The camera takes the viewport's view at this key's time (location, rotation and lens)");
    if r.ins.button("takeview", &format!("{}  Take the view", icons::CROSSHAIR), true) {
        let (position, rotation, fov) = crate::scene_ui::viewport_view(e);
        if let Some(rig) = items::rig_of_mut(q, track) {
            rig.set_view(key.t, position, rotation, fov, key.interp);
        }
        r.picked = Some("camera key view".into());
    }
    if r.ins.button("del", &format!("{}  Delete", icons::TRASH_2), true) {
        ui.request_delete = true;
    }
}

/// While placing: what is placed and what every copy takes.
fn draft(e: &mut Editor, ins: &mut dyn Inspector, ui: &mut SceneUi, create: &mut Create, p: &Project) {
    let Some(m) = create.making.clone() else { return };
    let faction = p.armies.get(create.draft.army).map(|a| a.faction.clone()).unwrap_or_default();
    match &m {
        Making::Unit(k) => {
            if let Some(card) = ui.lists.card(k, &faction)
                && let Some(img) = create.card(e, &card)
            {
                gui::image(img.id, v2(48.0 * img.w as f32 / img.h.max(1) as f32, 48.0));
                gui::same_line();
            }
            gui::begin_group();
            gui::text(&format!("Placing {}", ui.lists.unit_name(k)));
            gui::text_disabled("click where it stands");
            gui::end_group();
        }
        Making::Vfx(k) => {
            gui::text(&format!("Placing {k}"));
            gui::text_disabled("click where it plays");
        }
        Making::CameraPath => {
            gui::text("Laying a camera path");
            gui::text_disabled("click its points on the ground");
        }
    }
    gui::separator();
    let d = &mut create.draft;
    match &m {
        Making::Unit(k) => {
            let armies: Vec<String> =
                p.armies.iter().enumerate().map(|(i, a)| format!("{}: {}", i + 1, ui.lists.faction_name(&a.faction))).collect();
            let mut a = d.army.min(p.armies.len().saturating_sub(1)) as i32;
            ins.hint("The army every unit placed joins");
            if ins.edit_choice("draft.army", "Army", &mut a, &armies) {
                d.army = a.max(0) as usize;
            }
            let own = ui.lists.men.get(k).copied().unwrap_or(160);
            let mut men = i64::from(d.men);
            ins.hint(&format!("Men in each copy (the unit's own: {own})"));
            ins.edit_int_slider("draft.men", "Men", &mut men, 1, 1000);
            d.men = men.clamp(1, 10_000) as u32;
            ins.edit_float("draft.width", "Width", &mut d.width, 0.5, 2.0, 1000.0);
            ins.hint("Degrees from the army's facing (R / Shift+R)");
            ins.edit_slider("draft.turn", "Turn", &mut d.turn, -180.0, 180.0);
            ins.edit_bool("draft.general", "General", &mut d.general);
            ins.hint("One in a row of the army's deployment zone, without a click");
            if ins.button("draft.zone", &format!("{}  Add one in its zone", icons::PLUS), true) {
                let army = d.army.min(p.armies.len().saturating_sub(1));
                let n = p.units.iter().filter(|u| u.army == army).count() as f32;
                if let Some(a) = p.armies.get(army) {
                    let at = [a.deployment_centre[0] - 150.0 + 35.0 * (n % 9.0), a.deployment_centre[1] - 20.0 * (n / 9.0).floor()];
                    let lists = ui.lists.clone();
                    let item = create.place(e, &lists, p, &m, at, ui.clip, ui.time);
                    create.requests.extend(item.map(crate::create::CreateRequest::Placed));
                }
            }
        }
        Making::CameraPath => {
            ins.hint("Metres above the ground at each point");
            ins.edit_float("draft.camh", "Height", &mut d.cam_height, 0.5, 1.0, 500.0);
            ins.hint("Seconds from one point to the next");
            ins.edit_float("draft.camstep", "Seconds apart", &mut d.cam_step, 0.05, 0.2, 60.0);
            ins.edit_slider("draft.camfov", "Field of view", &mut d.cam_fov, 5.0, 120.0);
        }
        Making::Vfx(_) => {
            ins.hint("How long each plays, seconds");
            ins.edit_float("draft.len", "Length", &mut d.vfx_length, 0.05, 0.1, 600.0);
            ins.edit_float("draft.scale", "Scale", &mut d.vfx_scale, 0.01, 0.01, 100.0);
            ins.edit_slider("draft.turn", "Turn", &mut d.turn, -180.0, 180.0);
        }
    }
    if ins.button("draft.stop", "Stop placing", true) {
        create.stop();
    }
}
