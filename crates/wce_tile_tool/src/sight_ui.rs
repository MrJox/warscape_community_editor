//! Sight points (`WceSightPoint`, `wce_tile_editor::tile_document::sight`): the Inspector's rows below a selected one's properties (the
//! eye's presets, what it sees of the tile) and the text `tile_sight` logs. The shading itself is the document's.

use wce_editor::editor::Editor;
use wce_editor::gui;
use wce_scene::render_scene::DocumentId;
use wce_tile::new_instances::{SIGHT_EYE, SIGHT_POINT};
use wce_tile_editor::tile_document::{Tile, TileDocument};

use crate::tool::{TileTool, selected};

/// The ground views' checkbox's tooltip.
pub(crate) const SIGHT_TIP: &str = "What the sight points (Create > Sight point) see, shaded on the ground: green where a man standing there \
is seen whole, amber where only his head shows, red where he is hidden; nothing past a point's range. The ground, the buildings and the \
trees hide (a tree's crown lets a little through, a wood does not). Geometry only, not the game's spotting rules; the open tile only.";

/// The eye's presets (name, metres, what it is).
const EYES: [(&str, &str, &str); 3] =
    [("On foot", "1.7", "A man on foot: 1.7 m"), ("Mounted", "2.5", "A rider: 2.5 m"), ("Elephant", "4", "A rider on an elephant: 4 m")];

impl TileTool {
    /// The Inspector's rows of the selected sight points: the eye's presets (an edit goes to all of them) and what the first one sees.
    pub(crate) fn inspect_sight(&self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<TileDocument>(id) else { return };
        let elems: Vec<usize> = selected(e).into_iter().filter(|&s| d.tile().tscene().type_of(s) == SIGHT_POINT).collect();
        let Some(&first) = elems.first() else { return };
        gui::separator_text("Line of sight");
        let mut eye = None;
        for (k, (name, metres, tip)) in EYES.iter().enumerate() {
            if k > 0 {
                gui::same_line();
            }

            if gui::small_button(&format!("{name}##sight")) {
                eye = Some(*metres);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(&format!("The eye's height: {tip}"));
            }
        }

        let t = d.tile();
        let text = if !t.display().show_sight {
            "Hidden: Line of sight is off in the ground views (the chip at the top right).".to_owned()
        } else if !t.shown(first) {
            "Not shaded: the point is hidden.".to_owned()
        } else {
            match t.sight_view(first) {
                Some(v) => {
                    let c = v.counts;
                    format!(
                        "Of the ground within {:.0} m: {:.0} % seen whole, {:.0} % heads only, {:.0} % hidden.",
                        v.observer.range,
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
            "{text} Editor only: kept in tile.wce, never written for the Assembly Kit or the game. What hides is the ground, the buildings \
             and the trees as drawn; not the game's spotting rules."
        ));
        gui::pop_style_color(1);

        if let Some(metres) = eye
            && let Some(d) = e.docs.find_as_mut::<TileDocument>(id)
        {
            d.set_attribute_all(&elems, SIGHT_EYE, metres);
        }
    }
}

/// What `tile_sight` logs: whether the views show, and each visible point's.
pub(crate) fn summary(t: &Tile) -> String {
    let shown = t.display().show_sight;
    let points = t.sight_observers();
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
            let (o, c) = (v.observer, v.counts);
            out.push_str(&format!(
                "\n  element {} at ({:.1}, {:.1}), eye {} m, men {} m, range {} m: {} cells, whole {:.1} %, partly {:.1} %, hidden {:.1} %",
                v.elem,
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
