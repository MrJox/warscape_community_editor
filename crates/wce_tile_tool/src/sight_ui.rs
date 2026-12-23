//! Sight points (`WceSightPoint`, `wce_tile_editor::tile_document::sight`): the Inspector's rows below a selected one's properties (the
//! eye's presets, its unit, what it sees or reaches, the firing positions' check) and the text `tile_sight` and `tile_firing` log. The
//! units' projectiles come from the game's tables (the references' `UnitCatalog`) and are given to the tile; the shading and the check
//! are the document's.

use std::collections::HashMap;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::{gui, theme};
use wce_render::unit_catalog::{Missile, UnitCatalog};
use wce_scene::render_scene::DocumentId;
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT, SIGHT_UNIT};
use wce_tile::sight::{Counts, GRAVITY, Projectile, Seen};
use wce_tile_editor::tile_document::sight::{FIRING_GOOD, FIRING_POOR, FiringCheck, firing_colour, seen_colour};
use wce_tile_editor::tile_document::{Tile, TileDocument};

use crate::styled;
use crate::tool::{TileTool, selected};

/// The ground views' checkbox's tooltip.
pub(crate) const SIGHT_TIP: &str = "What the sight points (Create > Sight point) see, shaded on the ground: green where a man standing there \
is seen whole, amber where only his head shows, red where he is hidden; nothing past a point's range. A point with a unit that shoots \
shows what the unit can shoot from there instead: green hit and seen, amber hit only by an arc (unseen), red out of reach. The ground, \
the buildings and the trees hide and stop shots (a tree's crown lets a little through, a wood does not). Geometry and the projectile \
tables only, not the game's own rules; the open tile only.";

/// The eye's presets (name, metres).
const EYES: [(&str, &str); 3] = [("On foot", "1.7"), ("Mounted", "2.5"), ("Elephant", "4")];

/// The Shoots row's tooltip.
pub(crate) const SHOOTS_TIP: &str = "Its projectile (land_units > missile_weapons > projectiles): how far, how fast, how steep at most.";

/// The combo's entry for no unit.
const NO_UNIT: &str = "(none: what it sees)";

/// The sight points' units: the projectiles given to the open tile (from which catalog), the units that shoot, the combo's filter.
#[derive(Default)]
pub(crate) struct SightUnits {
    from: usize,
    missiles: Arc<HashMap<String, Projectile>>,
    catalog: Option<Arc<UnitCatalog>>,
    units: Vec<String>,
    filter: String,
}

/// A `projectiles` row as the sight's ballistics take it: degrees to radians; the table's gravity when it gives one (positive), else the
/// world's ([`GRAVITY`]; Attila's table has no gravity column, its engine uses 9.8).
pub(crate) fn projectile_of(m: &Missile) -> Projectile {
    Projectile {
        range: m.effective_range.max(0.0),
        min_range: m.minimum_range.max(0.0),
        max_elevation: m.max_elevation.clamp(0.0, 90.0).to_radians(),
        velocity: m.muzzle_velocity.max(0.0),
        gravity: if m.gravity > 0.0 { m.gravity } else { GRAVITY },
        high_arc: false,
    }
}

impl SightUnits {
    /// The unit catalog the units come from, once it is read.
    pub(crate) fn catalog(&self) -> Option<&Arc<UnitCatalog>> {
        self.catalog.as_ref()
    }

    /// The units that shoot, sorted.
    pub(crate) fn units(&self) -> &[String] {
        &self.units
    }
}

impl TileTool {
    /// Per frame: the units' projectiles given to the open tile once the unit tables are read, when it has a sight point or a firing
    /// check (the tables are read for it then).
    pub(crate) fn feed_sight_units(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let disp = d.tile().display();
        let wanted = d.tile().type_counts().contains_key(SIGHT_POINT)
            || !disp.firing_unit.is_empty()
            || !disp.attack_unit.is_empty()
            || self.battle_open;
        if !wanted {
            return;
        }

        let Some(catalog) = self.ref_units.catalog_for(e) else { return };
        let ptr = Arc::as_ptr(&catalog) as usize;
        if self.sight_units.from != ptr {
            let missiles: HashMap<String, Projectile> =
                catalog.land_units.iter().filter_map(|(k, l)| Some((k.clone(), projectile_of(l.missile.as_ref()?)))).collect();
            self.sight_units.units = catalog.missile_units().into_iter().map(str::to_owned).collect();
            self.sight_units.missiles = Arc::new(missiles);
            self.sight_units.catalog = Some(catalog);
            self.sight_units.from = ptr;
        }

        let missiles = self.sight_units.missiles.clone();
        if let Some(d) = e.docs.find_as_mut::<TileDocument>(id)
            && !Arc::ptr_eq(&d.tile().sight_missiles(), &missiles)
        {
            d.tile_mut().set_sight_missiles(missiles);
        }
    }

    /// The Inspector's rows of the selected sight points: the eye's presets and the unit (an edit goes to all of them), what the first
    /// one sees or reaches, and the firing positions' check with its unit.
    pub(crate) fn inspect_sight(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let elems: Vec<usize> = selected(e).into_iter().filter(|&s| d.tile().tscene().type_of(s) == SIGHT_POINT).collect();
        let Some(&first) = elems.first() else { return };
        gui::separator_text("Line of sight");
        let t = d.tile();
        let mut edits: Vec<(&str, String)> = vec![];

        // The eye: a preset, lit when the point's height is one.
        let eye = t.tscene().get(first, SIGHT_EYE).and_then(|v| v.trim().parse::<f32>().ok());
        let current = EYES.iter().position(|(_, m)| eye.is_some_and(|e| m.parse::<f32>().is_ok_and(|m| (m - e).abs() < 1e-3)));
        let r = styled::inspector_row(
            "Eye",
            "The eye's height as a man on foot (1.7 m), a rider (2.5 m) or a rider on an elephant (4 m); any other in Eye height above.",
        );
        let names = EYES.map(|(name, _)| name);
        if let Some(k) = styled::segmented("sight_eye", &names, current, r.width) {
            edits.push((SIGHT_EYE, EYES[k].1.to_owned()));
        }

        // The unit: one that shoots shows what it can shoot from here.
        let unit = t.tscene().get(first, SIGHT_UNIT).unwrap_or_default().trim().to_owned();
        let projectile = t.sight_missile(&unit);
        let r = styled::inspector_row(
            "Unit",
            "A unit that shoots: the point shows what it can shoot from here (its projectile's range and arcs) instead of what it sees. \
             Picking one sets the eye to a man on foot or a rider.",
        );
        if self.sight_units.catalog.is_none() {
            gui::text_disabled(crate::ref_units::no_units(e));
        } else {
            let mut items = vec![NO_UNIT.to_owned()];
            items.extend(self.sight_units.units.iter().cloned());
            let shown = if unit.is_empty() { NO_UNIT } else { unit.as_str() };
            gui::set_next_item_width(r.width);
            if let Some(picked) = wce_editor::pickers::search_combo("##sight_unit", "", &mut self.sight_units.filter, shown, &items) {
                let picked = if picked == NO_UNIT { String::new() } else { picked };
                let mounted =
                    self.sight_units.catalog.as_ref().and_then(|c| c.land_units.get(&picked)).is_some_and(|l| !l.mount.is_empty());
                if !picked.is_empty() {
                    edits.push((SIGHT_EYE, if mounted { "2.5" } else { "1.7" }.to_owned()));
                }

                edits.push((SIGHT_UNIT, picked));
            }
        }

        let mut high = None;
        if let Some(p) = projectile {
            styled::inspector_row("Shoots", SHOOTS_TIP);
            gui::text(&projectile_text(&p));

            // A shot takes the low arc; the high one lobs over what is in the way. On flat ground the high arc is never under 45
            // degrees: a projectile that can't go steeper has none.
            let (r, picked) = arcs_row(t);
            high = picked;

            if p.max_elevation <= std::f32::consts::FRAC_PI_4 + 1e-3 {
                r.next_line();
                gui::text_disabled(&format!(
                    "It can't lob (up to {:.0}°): the high arc adds next to nothing.",
                    p.max_elevation.to_degrees()
                ));
            }
        } else if !unit.is_empty() && t.sight_missiles_known() {
            styled::inspector_row("Shoots", "");
            gui::text_disabled("Nothing: the point shows what it sees.");
        }

        // What it sees or reaches, keyed by the shading's colours.
        let r = styled::inspector_row(
            "Ground",
            "Its share of the ground within its range (its unit's, when it shoots). What hides and stops shots is the ground, the \
             buildings and the trees as drawn: geometry, not the game's own rules.",
        );
        if !t.display().show_sight {
            gui::text_disabled("Not shown: Line of sight is off in the ground views.");
        } else if !t.shown(first) {
            gui::text_disabled("Not shown: the point is hidden.");
        } else {
            match t.sight_view(first) {
                Some(v) => keyed(r, &seen_keys(&v.counts, v.point.projectile.is_some())),

                None => gui::text_disabled("Working it out..."),
            }
        }

        // The firing positions' check with this point's unit.
        let mut firing = None;
        if projectile.is_some() {
            let mut on = t.display().firing_unit == unit;
            let (r, clicked) = styled::inspector_toggle_row(
                "sight_firing",
                "Firing check",
                &mut on,
                "Every firing position of the walls and buildings (their wall, crenel and window rows) coloured by how much of the ground \
                 in front of it this unit can shoot at from there: green most, amber some, red little; grey faces no ground; blue is under \
                 a roof (a tower's window: not judged).",
            );
            if clicked {
                firing = Some(if on { unit.clone() } else { String::new() });
            }

            match (on, t.firing_check()) {
                (false, _) => gui::text_disabled("The firing positions, with this unit"),
                (true, None) => gui::text_disabled("Checking..."),
                (true, Some(c)) => {
                    keyed(r, &firing_keys(&c));
                    r.next_line();
                    gui::text_disabled(&format!("of {} positions", c.samples.len()));
                }
            }
        }

        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        for (name, value) in edits {
            d.set_attribute_all(&elems, name, &value);
        }

        if let Some(unit) = firing {
            d.tile_mut().display_mut().firing_unit = unit;
        }

        if let Some(on) = high {
            d.tile_mut().display_mut().sight_high_arc = on;
        }
    }
}

/// A projectile in one line: how far (and not under), how fast, how steep at most.
pub(crate) fn projectile_text(p: &Projectile) -> String {
    let under = if p.min_range > 0.0 { format!(", not under {:.0} m", p.min_range) } else { String::new() };
    format!("{:.0} m{under}, {:.0} m/s, up to {:.0}°", p.range, p.velocity, p.max_elevation.to_degrees())
}

/// The arcs' row (low only, or low and high: one setting for every sight point and check); the new setting when one was picked.
pub(crate) fn arcs_row(t: &Tile) -> (styled::Row, Option<bool>) {
    let r = styled::inspector_row(
        "Arcs",
        "Low: a shot takes the low arc to its target, and what is in its way stops it. Low and high: the high arc counts too (lobbed \
         over walls and roofs, up to the projectile's highest elevation). Which arc the game takes is not known yet. For every sight \
         point, the firing check and the battle checks.",
    );
    let arcs = usize::from(t.display().sight_high_arc);
    let picked = styled::segmented("sight_arcs", &["Low", "Low and high"], Some(arcs), r.width).filter(|&k| k != arcs).map(|k| k == 1);
    (r, picked)
}

/// A shading's shares keyed by its colours: of what is reached (`reach`: hit and seen, hit only by an arc, out of reach) or seen.
pub(crate) fn seen_keys(c: &Counts, reach: bool) -> Vec<([f32; 3], String)> {
    let names = if reach { ["hit and seen", "hit only by an arc", "out of reach"] } else { ["seen whole", "head only", "hidden"] };
    [(Seen::Whole, c.whole), (Seen::Partly, c.partly), (Seen::Hidden, c.hidden)]
        .into_iter()
        .zip(names)
        .map(|((seen, n), name)| (seen_colour(seen), format!("{:.0} % {name}", c.percent(n))))
        .collect()
}

/// A firing check's classes keyed by the colours of its positions (good, so-so and poor always; facing no ground and under a roof when
/// there are any).
pub(crate) fn firing_keys(c: &FiringCheck) -> Vec<([f32; 3], String)> {
    let names = ["good", "so-so", "poor", "facing no ground", "under a roof"];
    c.classes()
        .into_iter()
        .enumerate()
        .filter(|&(k, n)| n > 0 || k < 3)
        .map(|(class, n)| (firing_colour(class), format!("{n} {}", names[class])))
        .collect()
}

/// Lines of a row, each after its colour key.
pub(crate) fn keyed(r: styled::Row, lines: &[([f32; 3], String)]) {
    for (k, (colour, text)) in lines.iter().enumerate() {
        if k > 0 {
            r.next_line();
        }

        key(*colour);
        gui::text(text);
    }
}

/// A colour key: a small square of a colour the viewport draws (`seen_colour`, `firing_colour`), the cursor after it on the same line
/// (a line of a row's height, as the first line of a row is).
pub(crate) fn key([r, g, b]: [f32; 3]) {
    gui::align_text_to_frame_padding();
    let h = gui::text_line_height();
    let at = gui::cursor_screen_pos();
    let s = h * 0.6;
    let top = at.y + (gui::frame_height() - s) * 0.5;
    gui::window_draw_list().rect_filled(gui::v2(at.x, top), gui::v2(at.x + s, top + s), theme::u32([r, g, b, 1.0]), 2.0);
    gui::dummy(gui::v2(s, h));
    gui::same_line();
}

/// A firing check in one line.
fn firing_line(c: &FiringCheck) -> String {
    let [good, soso, poor, none, covered] = c.classes();
    format!(
        "{} position(s): {good} reach {:.0} % or more of the ground in front, {soso} some, {poor} under {:.0} %{}{}.",
        c.samples.len(),
        FIRING_GOOD * 100.0,
        FIRING_POOR * 100.0,
        if none > 0 { format!(", {none} face no ground") } else { String::new() },
        if covered > 0 { format!(", {covered} under a roof (not judged)") } else { String::new() }
    )
}

/// What `tile_sight` logs: whether the views show, and each visible point's.
pub(crate) fn summary(t: &Tile) -> String {
    let shown = t.display().show_sight;
    let points = t.sight_points();
    let mut out = format!("line of sight {}: {} visible sight point(s)", if shown { "shown" } else { "hidden" }, points.len());
    if !shown || points.is_empty() {
        return out;
    }

    if t.sight_working() {
        out.push_str(", being worked out");
    }

    if let Some((views, seconds)) = t.sight_views() {
        out.push_str(&format!(", last worked out in {seconds:.2} s"));
        // The points' lengths in metres (they are worked out in the scene's units).
        let u = t.unit() as f32;
        for v in views {
            let (o, c) = (v.point.observer, v.counts);
            let unit = match v.point.projectile.map(|p| p.in_units(1.0 / u)) {
                Some(p) => {
                    format!(", unit {} ({:.0} m, {:.0} m/s, {:.0} deg)", v.point.unit, p.range, p.velocity, p.max_elevation.to_degrees())
                }
                None => String::new(),
            };
            out.push_str(&format!(
                "\n  element {} at ({:.1}, {:.1}), eye {} m, men {} m, range {} m{unit}: {} cells, whole {:.1} %, partly {:.1} %, hidden {:.1} %",
                v.point.elem,
                o.x,
                o.z,
                o.eye * u,
                o.target * u,
                o.range * u,
                c.total(),
                c.percent(c.whole),
                c.percent(c.partly),
                c.percent(c.hidden)
            ));
        }
    }

    out
}

/// What `tile_firing` logs: the check's unit, its positions by class, and the `worst` of them.
pub(crate) fn firing_summary(t: &Tile, worst: usize) -> String {
    let unit = &t.display().firing_unit;
    if unit.is_empty() {
        return "firing check off".to_owned();
    }

    let Some(p) = t.sight_missile(unit) else {
        return format!(
            "firing check of {unit}: {}",
            if t.sight_missiles_known() { "it does not shoot" } else { "the unit tables are being read" }
        );
    };
    let Some(c) = t.firing_check() else { return format!("firing check of {unit}: being worked out") };
    let arcs = if p.high_arc { "low and high arcs" } else { "low arc" };
    let mut out = format!(
        "firing check of {unit} ({:.0} m, {:.0} m/s, {:.0} deg, {arcs}): {}",
        p.range,
        p.velocity,
        p.max_elevation.to_degrees(),
        firing_line(&c)
    );
    let mut samples: Vec<_> = c.samples.iter().filter_map(|s| Some((s.share()?, s))).collect();
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (share, s) in samples.into_iter().take(worst) {
        out.push_str(&format!(
            "\n  element {} at ({:.1}, {:.1}, {:.1}) facing ({:.2}, {:.2}): {:.0} % of {} cells",
            s.elem,
            s.at.x,
            s.at.y,
            s.at.z,
            s.facing[0],
            s.facing[1],
            share * 100.0,
            s.all
        ));
    }

    out
}
