//! The Tile panel's *Battle checks* (`wce_tile_editor::tile_document::sight`): the firing check's unit, the ground the defenders cover
//! from their firing positions (what they can shoot, or see), the firing positions the attackers' unit can hit from their deployment
//! zone, and the deployment zones compared; and the text `tile_battle` logs.

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_scene::render_scene::DocumentId;
use wce_tile_editor::tile_document::sight::{DEFENCE_SIGHT_M, DefenceView, Exposure, Fairness};
use wce_tile_editor::tile_document::{Tile, TileDocument};

use crate::tool::TileTool;

/// The section's tooltip.
const TIP: &str = "Checks of how a battle on the tile could go, from the tile's geometry and the units' projectiles (the same as the \
sight points'): what the defenders cover from the walls' and buildings' firing positions, which of those positions the attackers can hit \
from their deployment zone, and how the deployment zones compare. Not the game's own rules; the open tile only.";

const NO_UNIT: &str = "(none)";

/// The combos' filters.
#[derive(Default)]
pub(crate) struct BattleUi {
    defender_filter: String,
    attacker_filter: String,
}

impl TileTool {
    /// Battle checks: the defenders' unit and shading, the attackers' unit, the deployment zones compared.
    pub(crate) fn draw_battle_section(&mut self, e: &mut Editor, id: DocumentId) {
        let open = gui::collapsing_header("Battle checks", 0);
        if gui::is_item_hovered() {
            gui::set_tooltip(TIP);
        }

        self.battle_open = open;
        if !open {
            return;
        }

        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let t = d.tile();
        let disp = t.display().clone();
        let mut defender = None;
        let mut attacker = None;
        let mut view = None;
        let mut high = None;
        let mut fair = None;
        if self.sight_units.catalog().is_none() {
            gui::text_disabled("Reading the unit tables...");
        } else {
            let mut items = vec![NO_UNIT.to_owned()];
            items.extend(self.sight_units.units().iter().cloned());

            gui::separator_text("Defenders");
            let shown = if disp.firing_unit.is_empty() { NO_UNIT } else { disp.firing_unit.as_str() };
            let tip = "The unit on the walls: every firing position of the walls and buildings is coloured by how much of the ground in \
                front of it this unit can shoot at (green most, amber some, red little; blue under a roof).";
            if let Some(p) = wce_editor::pickers::search_combo("Unit##defenders", tip, &mut self.battle_ui.defender_filter, shown, &items) {
                defender = Some(if p == NO_UNIT { String::new() } else { p });
            }

            if !disp.firing_unit.is_empty() {
                gui::text_disabled(&crate::sight_ui::firing_summary(t, 0));
            }

            let mut v = disp.defence_view;
            let mut radio = |label: &str, value: DefenceView, tip: &str| {
                if gui::radio_button(label, v == value) {
                    v = value;
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(tip);
                }
            };
            radio("No shading##defence", DefenceView::Off, "The ground is not shaded by what the defenders cover.");
            gui::same_line();
            radio(
                "Where they can't shoot##defence",
                DefenceView::Reach,
                "The ground in front of the firing positions shaded by what the defenders' unit can shoot from all of them together: green \
                 hit and seen, amber hit only by an arc, red in range of some but hit by none (dead ground: where attackers are safe). \
                 Needs the unit.",
            );
            gui::same_line();
            radio(
                "Where they can't see##defence",
                DefenceView::Sight,
                &format!(
                    "The ground in front of the firing positions shaded by what is seen from all of them together (within \
                     {DEFENCE_SIGHT_M} m): red where nobody on the walls sees a man standing (the blind approaches), amber heads only. \
                     Needs no unit."
                ),
            );
            if v != disp.defence_view {
                view = Some(v);
            }

            if let Some(s) = t.defence_shading() {
                let c = s.counts;
                gui::text_disabled(&format!(
                    "Of the ground in front of them: {:.0} % {}, {:.0} % {}, {:.0} % {}.",
                    c.percent(c.whole),
                    if s.view == DefenceView::Reach { "hit and seen" } else { "seen whole" },
                    c.percent(c.partly),
                    if s.view == DefenceView::Reach { "hit only by an arc" } else { "heads only" },
                    c.percent(c.hidden),
                    if s.view == DefenceView::Reach { "out of their reach" } else { "unseen" },
                ));
            } else if disp.defence_view == DefenceView::Reach && disp.firing_unit.is_empty() {
                gui::text_disabled("Pick the defenders' unit.");
            } else if disp.defence_view != DefenceView::Off {
                gui::text_disabled("Working it out...");
            }

            gui::separator_text("Attackers");
            let shown = if disp.attack_unit.is_empty() { NO_UNIT } else { disp.attack_unit.as_str() };
            let tip = "The attackers' unit that shoots (archers, artillery): each firing position is marked a little over its line, pink \
                where this unit can hit a man there from somewhere in the attackers' deployment zone (the alliance other than 1), blue where it can't.";
            if let Some(p) = wce_editor::pickers::search_combo("Unit##attackers", tip, &mut self.battle_ui.attacker_filter, shown, &items) {
                attacker = Some(if p == NO_UNIT { String::new() } else { p });
            }

            if !disp.attack_unit.is_empty() {
                gui::text_disabled(&exposure_line(t));
            }

            let mut on = disp.sight_high_arc;
            if gui::checkbox("High arcs too##battle", &mut on) {
                high = Some(on);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "Shots may take the high arc too, over what is in the way of the low one (for every check and sight point).",
                );
            }
        }

        gui::separator_text("Deployment zones");
        let mut on = disp.fairness;
        if gui::checkbox("Compare the deployment zones", &mut on) {
            fair = Some(on);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "Each alliance's deployment zone against the other's: how high it is, how much of it is higher than the other, how much \
                 is under cover (trees, buildings), how much of the other zone a man in it sees, and how far its middle is from each \
                 capture point.",
            );
        }

        if disp.fairness {
            for line in fairness_text(t).lines() {
                gui::text_disabled(line);
            }
        }

        let Some(d) = e.docs.find_as_mut::<TileDocument>(id) else { return };
        let disp = d.tile_mut().display_mut();
        if let Some(u) = defender {
            disp.firing_unit = u;
        }

        if let Some(u) = attacker {
            disp.attack_unit = u;
        }

        if let Some(v) = view {
            disp.defence_view = v;
        }

        if let Some(h) = high {
            disp.sight_high_arc = h;
        }

        if let Some(f) = fair {
            disp.fairness = f;
        }
    }
}

/// The exposure in one line.
fn exposure_of_line(x: &Exposure) -> String {
    if !x.note.is_empty() {
        return format!("Not checked: {}.", x.note);
    }

    let hit = x.posts.iter().filter(|p| p.from.is_some()).count();
    let nearest = x.posts.iter().filter_map(|p| p.from).fold(f32::MAX, f32::min);
    format!(
        "{hit} of {} firing position(s) can be hit from the attackers' zone{}; {} can't.",
        x.posts.len(),
        if hit > 0 { format!(" (from {nearest:.0} m away at the nearest)") } else { String::new() },
        x.posts.len() - hit
    )
}

/// The attackers' check as the section and the log say it.
pub(crate) fn exposure_line(t: &Tile) -> String {
    let unit = &t.display().attack_unit;
    match (t.sight_missile(unit), t.exposure()) {
        (None, _) if t.sight_missiles_known() => format!("{unit} does not shoot."),
        (None, _) => "The unit tables are being read...".to_owned(),
        (Some(_), None) => "Working it out...".to_owned(),
        (Some(p), Some(x)) => format!("{} ({:.0} m): {}", unit, p.range, exposure_of_line(&x)),
    }
}

fn fairness_lines(f: &Fairness) -> String {
    if !f.note.is_empty() {
        return format!("Not compared: {}.", f.note);
    }

    let mut out = String::new();
    for (s, captures) in &f.zones {
        let who = match s.alliance.as_str() {
            "1" => "Defenders (alliance 1)".to_owned(),
            a => format!("Alliance {a}"),
        };
        out += &format!(
            "{who}: {:.0} m², {:+.1} m against the tile's mean, {:.0} % higher than the other, {:.0} % under cover, sees {:.0} % of the other.\n",
            s.area,
            s.height,
            s.high_share * 100.0,
            s.cover_share * 100.0,
            s.sees_other * 100.0
        );
        if !captures.is_empty() {
            let list: Vec<String> = captures.iter().map(|(n, d)| format!("{n} {d:.0} m")).collect();
            out += &format!("    to the capture points: {}\n", list.join(", "));
        }
    }

    out
}

/// The deployment zones compared, as the section and the log say it.
pub(crate) fn fairness_text(t: &Tile) -> String {
    match t.fairness() {
        Some(f) => fairness_lines(&f),
        None if t.display().fairness => "Working it out...".to_owned(),
        None => "off".to_owned(),
    }
}

/// What `tile_battle` logs.
pub(crate) fn summary(t: &Tile) -> String {
    let d = t.display();
    let mut out = format!("defenders' unit: {}", if d.firing_unit.is_empty() { "none" } else { &d.firing_unit });
    out += &match (d.defence_view, t.defence_shading()) {
        (DefenceView::Off, _) => ", no shading".to_owned(),
        (_, None) => ", shading: being worked out".to_owned(),
        (v, Some(s)) => {
            let c = s.counts;
            format!(
                ", shading {}: whole {:.1} %, partly {:.1} %, none {:.1} % of {} cells",
                if v == DefenceView::Reach { "reach" } else { "sight" },
                c.percent(c.whole),
                c.percent(c.partly),
                c.percent(c.hidden),
                c.total()
            )
        }
    };
    if let Some((_, seconds)) = t.sight_views().filter(|_| !t.sight_working()) {
        out += &format!(" (worked out in {seconds:.2} s)");
    }

    if !d.attack_unit.is_empty() {
        out += &format!("\nattackers: {}", exposure_line(t));
    }

    if d.fairness {
        out += &format!("\ndeployment zones:\n{}", fairness_text(t).trim_end());
    }

    out
}
