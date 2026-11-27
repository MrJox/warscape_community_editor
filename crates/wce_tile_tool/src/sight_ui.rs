//! Sight points (`WceSightPoint`, `wce_tile_editor::tile_document::sight`): the Inspector's rows below a selected one's properties (the
//! eye's presets, its unit, what it sees or reaches, the firing positions' check) and the text `tile_sight` and `tile_firing` log. The
//! units' projectiles come from the game's tables (the references' `UnitCatalog`) and are given to the tile; the shading and the check
//! are the document's.

use std::collections::HashMap;
use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_render::unit_catalog::{Missile, UnitCatalog};
use wce_scene::render_scene::DocumentId;
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT, SIGHT_UNIT};
use wce_tile::sight::{GRAVITY, Projectile};
use wce_tile_editor::tile_document::sight::{FIRING_GOOD, FIRING_POOR, FiringCheck};
use wce_tile_editor::tile_document::{Tile, TileDocument};

use crate::tool::{TileTool, selected};

/// The ground views' checkbox's tooltip.
pub(crate) const SIGHT_TIP: &str = "What the sight points (Create > Sight point) see, shaded on the ground: green where a man standing there \
is seen whole, amber where only his head shows, red where he is hidden; nothing past a point's range. A point with a unit that shoots \
shows what the unit can shoot from there instead: green hit and seen, amber hit only by an arc (unseen), red out of reach. The ground, \
the buildings and the trees hide and stop shots (a tree's crown lets a little through, a wood does not). Geometry and the projectile \
tables only, not the game's own rules; the open tile only.";

/// The eye's presets (name, metres, what it is).
const EYES: [(&str, &str, &str); 3] =
    [("On foot", "1.7", "A man on foot: 1.7 m"), ("Mounted", "2.5", "A rider: 2.5 m"), ("Elephant", "4", "A rider on an elephant: 4 m")];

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
/// world's ([`GRAVITY`], ASSUMPTION).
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
        let mut edits: Vec<(&str, String)> = vec![];
        for (k, (name, metres, tip)) in EYES.iter().enumerate() {
            if k > 0 {
                gui::same_line();
            }

            if gui::small_button(&format!("{name}##sight")) {
                edits.push((SIGHT_EYE, (*metres).to_owned()));
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("The eye's height: {tip}"));
            }
        }

        // The unit: one that shoots shows what it can shoot from here.
        let t = d.tile();
        let unit = t.tscene().get(first, SIGHT_UNIT).unwrap_or_default().trim().to_owned();
        let projectile = t.sight_missile(&unit);
        if self.sight_units.catalog.is_none() {
            gui::text_disabled("Reading the unit tables...");
        } else {
            let mut items = vec![NO_UNIT.to_owned()];
            items.extend(self.sight_units.units.iter().cloned());
            let shown = if unit.is_empty() { NO_UNIT } else { unit.as_str() };
            let tip = "A unit that shoots: the point shows what it can shoot from here (its projectile's range and arcs) instead of what \
                it sees. Picking one sets the eye to a man on foot or a rider.";
            if let Some(picked) = wce_editor::pickers::search_combo("Unit##sight", tip, &mut self.sight_units.filter, shown, &items) {
                let picked = if picked == NO_UNIT { String::new() } else { picked };
                let mounted =
                    self.sight_units.catalog.as_ref().and_then(|c| c.land_units.get(&picked)).is_some_and(|l| !l.mount.is_empty());
                if !picked.is_empty() {
                    edits.push((SIGHT_EYE, if mounted { "2.5" } else { "1.7" }.to_owned()));
                }

                edits.push((SIGHT_UNIT, picked));
            }
        }

        if let Some(p) = projectile {
            gui::text_disabled(&format!(
                "Shoots {:.0} m (not under {:.0} m), at {:.0} m/s, up to {:.0} degrees.",
                p.range,
                p.min_range,
                p.velocity,
                p.max_elevation.to_degrees()
            ));
        } else if !unit.is_empty() && t.sight_missiles_known() {
            gui::text_disabled("This unit does not shoot: the point shows what it sees.");
        }

        let text = if !t.display().show_sight {
            "Hidden: Line of sight is off in the ground views (the chip at the top right).".to_owned()
        } else if !t.shown(first) {
            "Not shaded: the point is hidden.".to_owned()
        } else {
            match t.sight_view(first) {
                Some(v) if v.point.projectile.is_some() => {
                    let c = v.counts;
                    format!(
                        "Of the ground in its range: {:.0} % hit and seen, {:.0} % hit only by an arc (unseen), {:.0} % out of reach.",
                        c.percent(c.whole),
                        c.percent(c.partly),
                        c.percent(c.hidden)
                    )
                }

                Some(v) => {
                    let c = v.counts;
                    format!(
                        "Of the ground within {:.0} m: {:.0} % seen whole, {:.0} % heads only, {:.0} % hidden.",
                        v.point.observer.range,
                        c.percent(c.whole),
                        c.percent(c.partly),
                        c.percent(c.hidden)
                    )
                }

                None => "Working it out...".to_owned(),
            }
        };

        gui::push_style_color(gui::COL_TEXT, gui::style_color(gui::COL_TEXT_DISABLED));
        gui::text_wrapped(&format!(
            "{text} Editor only: kept in tile.wce, never written for the Assembly Kit or the game. What hides and stops shots is the \
             ground, the buildings and the trees as drawn; not the game's own rules."
        ));
        gui::pop_style_color(1);

        // The arcs, and the firing positions' check with this point's unit.
        let mut firing = None;
        let mut high = None;
        if projectile.is_some() {
            let mut on = t.display().sight_high_arc;
            if gui::checkbox("High arcs too##sight", &mut on) {
                high = Some(on);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Off: a shot takes the low arc to its target, and what is in its way stops it. On: the high arc counts too (lobbed \
                     over walls and roofs, up to the projectile's highest elevation). Which arc the game takes is not known yet; for all \
                     the sight points and the firing check.",
                );
            }

            let mut on = t.display().firing_unit == unit;
            if gui::checkbox("Check the firing positions with this unit##sight", &mut on) {
                firing = Some(if on { unit.clone() } else { String::new() });
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Every firing position of the walls and buildings (their wall, crenel and window rows), coloured by how much of the \
                     ground in front of it this unit can shoot at from there: green most, amber some, red little; grey faces no ground; blue is under a roof (a tower's window: not judged).",
                );
            }

            if on {
                gui::text_disabled(&match t.firing_check() {
                    Some(c) => firing_line(&c),
                    None => "Checking...".to_owned(),
                });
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
        for v in views {
            let (o, c) = (v.point.observer, v.counts);
            let unit = match v.point.projectile {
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
                o.eye,
                o.target,
                o.range,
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
