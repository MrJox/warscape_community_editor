//! The Tile panel's *Battle checks* (`wce_tile_editor::tile_document::sight`): the firing check's unit, the ground the defenders cover
//! from their firing positions (what they can shoot, or see), the firing positions the attackers' unit can hit from their deployment
//! zone, and the deployment zones compared; and the text `tile_battle` logs.

use wce_editor::editor::Editor;
use wce_editor::{gui, icons, theme};
use wce_scene::render_scene::DocumentId;
use wce_tile::sight::ZoneStats;
use wce_tile_editor::tile_document::sight::{DEFENCE_SIGHT_M, DefenceView, EXPOSED, Exposure, Fairness, SHELTERED};
use wce_tile_editor::tile_document::{Tile, TileDocument};

use crate::styled;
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
    /// Battle checks: the defenders' unit and shading, the attackers' unit, the arcs, the deployment zones compared; on rows lined up
    /// as the Inspector's (`styled::inspector_row`), the shares keyed by the colours the viewport draws them in.
    pub(crate) fn draw_battle_section(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let disp = d.tile().display().clone();
        let any = !disp.firing_unit.is_empty() || !disp.attack_unit.is_empty() || disp.defence_view != DefenceView::Off || disp.fairness;
        let reveal = std::mem::take(&mut self.battle_reveal);
        if reveal {
            gui::set_next_item_open(true, gui::COND_ALWAYS);
        }

        let title = if any { format!("{}  Battle checks###battle", icons::SWORDS) } else { "Battle checks###battle".to_owned() };
        let open = gui::collapsing_header(&title, 0);
        if reveal {
            gui::set_scroll_here_y(0.0);
        }
        if gui::is_item_hovered() {
            gui::set_tooltip(TIP);
        }

        self.battle_open = open;
        if !open {
            return;
        }

        let t = d.tile();
        let mut defender = None;
        let mut attacker = None;
        let mut view = None;
        let mut high = None;
        let mut fair = None;
        let unit_row = |label: &str, tip: &str, filter: &mut String, unit: &str, items: &[String]| {
            let r = styled::inspector_row("Unit", tip);
            gui::set_next_item_width(r.width);
            let shown = if unit.is_empty() { NO_UNIT } else { unit };
            wce_editor::pickers::search_combo(label, "", filter, shown, items).map(|p| if p == NO_UNIT { String::new() } else { p })
        };
        let shoots_row = |unit: &str| match t.sight_missile(unit) {
            Some(p) => {
                styled::inspector_row("Shoots", crate::sight_ui::SHOOTS_TIP);
                gui::text(&crate::sight_ui::projectile_text(&p));
            }

            None if !unit.is_empty() && t.sight_missiles_known() => {
                styled::inspector_row("Shoots", "");
                gui::text_disabled("Nothing: this unit does not shoot.");
            }

            None => {}
        };

        let mut items = vec![NO_UNIT.to_owned()];
        items.extend(self.sight_units.units().iter().cloned());
        let reading = self.sight_units.catalog().is_none();

        // The defenders: their unit's firing check, and the ground in front of them shaded.
        gui::separator_text("Defenders");
        if reading {
            gui::text_disabled(crate::ref_units::no_units(e));
        } else {
            let tip = "The unit on the walls: every firing position of the walls and buildings is coloured by how much of the ground in \
                       front of it this unit can shoot at (green most, amber some, red little; blue under a roof).";
            defender = unit_row("##defenders", tip, &mut self.battle_ui.defender_filter, &disp.firing_unit, &items);
            shoots_row(&disp.firing_unit);
            if !disp.firing_unit.is_empty() && t.sight_missile(&disp.firing_unit).is_some() {
                let r = styled::inspector_row(
                    "Positions",
                    "The firing positions by how much of the ground in front of each this unit can shoot at, in the colours they are \
                     drawn in over their lines.",
                );
                match t.firing_check() {
                    Some(c) => {
                        crate::sight_ui::keyed(r, &crate::sight_ui::firing_keys(&c));
                        r.next_line();
                        gui::text_disabled(&format!("of {} positions", c.samples.len()));
                    }

                    None => gui::text_disabled("Checking..."),
                }
            }
        }

        let r = styled::inspector_row(
            "Shading",
            &format!(
                "The ground in front of the firing positions shaded by what they cover together. Can't shoot: what the defenders' unit \
                 can shoot from all of them (red: in range of some, hit by none: dead ground, where attackers are safe; needs the unit). \
                 Can't see: what is seen from all of them within {DEFENCE_SIGHT_M} m (red: nobody on the walls sees a man standing \
                 there, the blind approaches; needs no unit)."
            ),
        );
        let views = [DefenceView::Off, DefenceView::Reach, DefenceView::Sight];
        let current = views.iter().position(|&v| v == disp.defence_view);
        if let Some(k) = styled::segmented("defence_view", &["Off", "Can't hit", "Can't see"], current, r.width) {
            view = Some(views[k]).filter(|&v| v != disp.defence_view);
        }

        if disp.defence_view != DefenceView::Off {
            let r = styled::inspector_row("Ground", "Of the ground in front of the firing positions, in the colours it is shaded in.");
            match t.defence_shading() {
                Some(s) => crate::sight_ui::keyed(r, &crate::sight_ui::seen_keys(&s.counts, s.view == DefenceView::Reach)),
                None if disp.defence_view == DefenceView::Reach && disp.firing_unit.is_empty() => {
                    gui::text_disabled("Pick the defenders' unit.");
                }

                None => gui::text_disabled("Working it out..."),
            }
        }

        // The attackers: which firing positions their unit can hit from their deployment zone.
        gui::separator_text("Attackers");
        if !reading {
            let tip = "The attackers' unit that shoots (archers, artillery): each firing position is marked a little over its line, pink \
                       where this unit can hit a man there from somewhere in the attackers' deployment zone (the alliance other than \
                       1), blue where it can't.";
            attacker = unit_row("##attackers", tip, &mut self.battle_ui.attacker_filter, &disp.attack_unit, &items);
            shoots_row(&disp.attack_unit);
            if !disp.attack_unit.is_empty() && t.sight_missile(&disp.attack_unit).is_some() {
                let r = styled::inspector_row("Positions", "The firing positions, in the colours they are marked in.");
                exposure_rows(r, t);
            }
        }

        // The arcs: one setting for every check (and the sight points).
        if !reading {
            gui::spacing();
            high = crate::sight_ui::arcs_row(t).1;
        }

        // The deployment zones, side by side.
        gui::separator_text("Deployment zones");
        let mut on = disp.fairness;
        let (_, clicked) = styled::inspector_toggle_row(
            "battle_zones",
            "Compare",
            &mut on,
            "Each alliance's deployment zone against the other's: its area, how high it is, how much of it is higher than the other, \
             how much is under cover (trees, buildings), how much of the other zone a man in it sees, and how far its middle is from \
             each capture point.",
        );
        if clicked {
            fair = Some(on);
        }

        if on {
            match t.fairness() {
                // On a line of its own, the panel's width.
                Some(f) if f.note.is_empty() => {
                    gui::new_line();
                    fairness_table(&f);
                }

                Some(f) => gui::text_disabled(&format!("Not compared: {}.", f.note)),
                None => gui::text_disabled("Working it out..."),
            }
        } else {
            gui::text_disabled("The two zones side by side");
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

/// The attackers' check as rows: the positions they can hit (and from how near), and those they can't, keyed by their marks' colours.
fn exposure_rows(r: styled::Row, t: &Tile) {
    let Some(x) = t.exposure() else {
        gui::text_disabled("Working it out...");
        return;
    };
    if !x.note.is_empty() {
        gui::text_disabled(&format!("Not checked: {}.", x.note));
        return;
    }

    let hit = x.posts.iter().filter(|p| p.from.is_some()).count();
    let nearest = x.posts.iter().filter_map(|p| p.from).fold(f32::MAX, f32::min);
    crate::sight_ui::keyed(r, &[(EXPOSED, format!("{hit} can be hit")), (SHELTERED, format!("{} can't", x.posts.len() - hit))]);
    r.next_line();
    gui::text_disabled(&format!("of {} positions", x.posts.len()));
    if hit > 0 {
        r.next_line();
        gui::text_disabled(&format!("the nearest shot from {nearest:.0} m"));
    }
}

/// The deployment zones side by side: a column each, a row of each measure and of each capture point's distance.
fn fairness_table(f: &Fairness) {
    let flags = gui::TABLE_SIZING_STRETCH_PROP | gui::TABLE_ROW_BG | gui::TABLE_BORDERS_INNER_V;
    if !gui::begin_table("battle_zones_table", 1 + f.zones.len() as i32, flags, gui::v2(0.0, 0.0)) {
        return;
    }

    gui::table_setup_column("", 0, 1.4);
    let two_sides = f.zones.len() == 2 && f.zones.iter().any(|(s, _)| s.alliance == "1");
    for (s, _) in &f.zones {
        gui::table_setup_column(&alliance_name(&s.alliance, two_sides), 0, 1.0);
    }

    gui::table_headers_row();
    let area = |a: f32| if a >= 10_000.0 { format!("{:.1} ha", a / 10_000.0) } else { format!("{a:.0} m²") };
    let pct = |v: f32| format!("{:.0} %", v * 100.0);
    let measures: [(&str, &str, Box<dyn Fn(&ZoneStats) -> String>); 5] = [
        ("Area", "Its area (additive polygons less subtractive ones).", Box::new(move |s| area(s.area))),
        ("Height", "Its mean height against the tile's.", Box::new(|s| format!("{:+.1} m", s.height))),
        ("Higher", "How much of it is higher than the other zone's mean.", Box::new(move |s| pct(s.high_share))),
        ("Under cover", "How much of it is under a tree's crown or a building.", Box::new(move |s| pct(s.cover_share))),
        ("Sees the other", "How much of the other zone a man standing in it sees (within 1000 m).", Box::new(move |s| pct(s.sees_other))),
    ];
    let label = |text: &str, tip: &str| {
        gui::table_next_column();
        gui::text_colored(theme::dim(), text);
        if !tip.is_empty() && gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
    };
    for (name, tip, value) in &measures {
        gui::table_next_row();
        label(name, tip);
        for (s, _) in &f.zones {
            gui::table_next_column();
            gui::text(&value(s));
        }
    }

    // The capture points: each zone's middle's distance to them.
    let mut points: Vec<&str> = vec![];
    for (_, captures) in &f.zones {
        for (n, _) in captures {
            if !points.contains(&n.as_str()) {
                points.push(n);
            }
        }
    }

    for p in points {
        gui::table_next_row();
        label(&format!("To {p}"), "How far the zone's middle is from this capture point.");
        for (_, captures) in &f.zones {
            gui::table_next_column();
            match captures.iter().find(|(n, _)| n == p) {
                Some((_, d)) => gui::text(&format!("{d:.0} m")),
                None => gui::text_disabled("-"),
            }
        }
    }

    gui::end_table();
}

/// An alliance as the zones' table heads it: the defenders (alliance 1) and, when there are just the two, the attackers (as the
/// attackers' check takes them).
fn alliance_name(a: &str, two_sides: bool) -> String {
    match a {
        "1" => "Defenders".to_owned(),
        _ if two_sides => "Attackers".to_owned(),
        a => format!("Alliance {a}"),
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
