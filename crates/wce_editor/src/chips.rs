//! The viewport's own chips at its top right (docs/tools/tile/editing_and_controls.md), for every tool: the camera's (the editor or game
//! view, the camera mode and its options, and the tool's part: the Tile tool's camera views) and the snapping's (the gizmo's steps, and the
//! tool's part: the Tile tool's grid and points). A tool's chips go left of them (`Viewport::chips_width`, `Viewport::chips_top`).

use crate::editor::Editor;
use crate::{gui, icons, theme};
use wce_editor_core::camera_controller::CameraMode;

const GIZMO_STEP_TIP: &str = "The gizmo's own steps (ImGuizmo's snap): a move, a turn or a scale goes by whole steps from where the drag began. \
For every tool; a tool's snapping (below) then applies on top of it.";

/// A chip's padding: all of its pill.
const CHIP_PADDING: gui::Vec2 = gui::Vec2 { x: 12.0, y: 8.0 };

/// Space between a chip's popup and its pill, and the window's edge.
const POPUP_GAP: f32 = 4.0;
const POPUP_MARGIN: f32 = 8.0;

/// [`gui::begin_popup`] for the chip drawn last: the popup hangs from the pill every frame, so that it follows the pill when the window or the
/// layout changes, on the side of the pill the window has room on, and never longer than that room. It can be pinned (see
/// [`begin_chip_popup_at`]); end it with [`end_chip_popup`].
pub fn begin_chip_popup(id: &str) -> bool {
    let (lo, hi) = gui::item_rect();
    let display = gui::io().DisplaySize;
    let right = (lo.x + hi.x) * 0.5 > display.x * 0.5;
    let below = (lo.y + hi.y) * 0.5 < display.y * 0.5;
    let at = gui::v2(if right { hi.x } else { lo.x }, if below { hi.y + POPUP_GAP } else { lo.y - POPUP_GAP });
    begin_chip_popup_at(id, at, gui::v2(if right { 1.0 } else { 0.0 }, if below { 0.0 } else { 1.0 }))
}

/// A chip's popup at `at` (`pivot`: which of its corners is there), never longer than the window has room for. A pin at its top right keeps
/// it open: a pinned popup is drawn as a plain window at the same place, which an outside click does not close and which leaves the
/// viewport its clicks and strokes (a popup closes on any click outside, and blocks the viewport while open); the pin again goes back to a
/// popup, its chip closes it. The pinned popups are kept in the settings (`[tools.chips] pinned`). End it with [`end_chip_popup`].
pub fn begin_chip_popup_at(id: &str, at: gui::Vec2, pivot: gui::Vec2) -> bool {
    let display = gui::io().DisplaySize;
    let below = pivot.y < 0.5;
    let room = if below { display.y - at.y } else { at.y } - POPUP_MARGIN;
    let place = || {
        gui::set_next_window_pos(at, gui::COND_ALWAYS, pivot);
        gui::set_next_window_size_max(gui::v2(display.x - 2.0 * POPUP_MARGIN, room.max(80.0)));
    };

    if pinned(id) {
        // Its chip was clicked (that opens the popup): unpinned and closed.
        if gui::is_popup_open(id) {
            set_pinned(id, false);
            REOPEN.with(|r| r.borrow_mut().take());
            if gui::begin_popup(id) {
                gui::close_current_popup();
                gui::end_popup();
            }

            return false;
        }

        place();
        let flags = gui::WINDOW_NO_TITLE_BAR
            | gui::WINDOW_NO_RESIZE
            | gui::WINDOW_NO_MOVE
            | gui::WINDOW_ALWAYS_AUTO_RESIZE
            | gui::WINDOW_NO_SAVED_SETTINGS
            | gui::WINDOW_NO_DOCKING
            | gui::WINDOW_NO_COLLAPSE;
        gui::begin(&format!("##pinned{id}"), None, flags);
        DRAWN.with(|d| d.borrow_mut().push(true));
        if pin_button(id, true) {
            set_pinned(id, false);
        }

        return true;
    }

    // Unpinned from its window last frame: it goes on as a popup.
    if REOPEN.with(|r| r.borrow_mut().take_if(|r| r == id).is_some()) {
        gui::open_popup(id);
    }

    place();
    if !gui::begin_popup(id) {
        return false;
    }

    DRAWN.with(|d| d.borrow_mut().push(false));
    if pin_button(id, false) {
        set_pinned(id, true);
        gui::close_current_popup();
    }

    true
}

/// Ends a chip's popup begun (true) with [`begin_chip_popup`] or [`begin_chip_popup_at`].
pub fn end_chip_popup() {
    if DRAWN.with(|d| d.borrow_mut().pop()).unwrap_or(false) {
        gui::end();
    } else {
        gui::end_popup();
    }
}

/// The pin at the popup's top right, over its first row (the cursor goes back where it was): true when clicked.
fn pin_button(id: &str, on: bool) -> bool {
    let start = gui::cursor_screen_pos();
    let icon = if on { icons::PIN_OFF } else { icons::PIN };
    let width = gui::button_width(icon);
    let right = start.x + gui::content_region_avail().x;
    gui::set_cursor_screen_pos(gui::v2((right - width).max(start.x + 80.0), start.y));
    if on {
        let h = theme::palette().highlight;
        gui::push_style_color(gui::COL_TEXT, gui::v4(h[0], h[1], h[2], h[3]));
    }

    gui::push_style_color(gui::COL_BUTTON, gui::v4(0.0, 0.0, 0.0, 0.0));
    let clicked = gui::small_button(&format!("{icon}##pin{id}"));
    gui::pop_style_color(if on { 2 } else { 1 });
    if gui::is_item_hovered() {
        gui::set_tooltip(if on {
            "Pinned: stays open while you work in the viewport. Click: unpin (its chip closes it)"
        } else {
            "Pin: keep this open while you work in the viewport"
        });
    }

    gui::set_cursor_screen_pos(start);
    clicked
}

/// Whether the chip popup `id` is pinned.
pub fn pinned(id: &str) -> bool {
    PINNED.with(|p| p.borrow().iter().any(|x| x == id))
}

/// Pins or unpins the chip popup `id` (written to the settings the next frame); one unpinned goes on as a popup.
pub fn set_pinned(id: &str, on: bool) {
    PINNED.with(|p| {
        let mut p = p.borrow_mut();
        if on && !p.iter().any(|x| x == id) {
            p.push(id.to_owned());
        } else if !on {
            p.retain(|x| x != id);
        }
    });
    if !on {
        REOPEN.with(|r| *r.borrow_mut() = Some(id.to_owned()));
    }

    PINS_CHANGED.with(|c| c.set(true));
}

/// The chips' settings (`[tools.chips]`).
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ChipSettings {
    /// The pinned chip popups' ids.
    pinned: Vec<String>,
}

const SETTINGS_ID: &str = "chips";

/// Reads the pinned popups from the settings the first time, and writes them when they changed.
fn sync_pins(e: &mut Editor) {
    if !PINS_READ.with(|r| r.replace(true)) {
        let s: ChipSettings = e.tool_settings(SETTINGS_ID);
        PINNED.with(|p| *p.borrow_mut() = s.pinned);
    }

    if PINS_CHANGED.with(|c| c.replace(false)) {
        let pinned = PINNED.with(|p| p.borrow().clone());
        e.update_tool_settings(SETTINGS_ID, |s: &mut ChipSettings| s.pinned = pinned);
    }
}

/// A bar between two groups of chips in a pill, in line with them.
pub fn chip_separator() {
    gui::push_style_var_v(gui::VAR_FRAME_PADDING, gui::v2(2.0, CHIP_PADDING.y));
    gui::align_text_to_frame_padding();
    gui::text_disabled("|");
    gui::pop_style_var(1);
    gui::same_line_touching();
}

thread_local! {
    /// The chip clicked last (its popup is the one open, if any): a click on it while blocked closes the popup rather than opening it again.
    static LAST_CHIP: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// The pinned chip popups.
    static PINNED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Whether the pins were read from the settings, and whether they changed since they were written.
    static PINS_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PINS_CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A popup unpinned from its window, to open as a popup the next frame.
    static REOPEN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// The chip popups begun and not ended: true for one drawn as a pinned window.
    static DRAWN: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A chip: an icon that is all of its pill (`gui::begin_pill`), lit while `on`; true when clicked.
pub fn chip(on: bool, icon: &str, id: &str, tip: &str) -> bool {
    if on {
        let h = theme::palette().highlight;
        gui::push_style_color(gui::COL_TEXT, gui::v4(h[0], h[1], h[2], h[3]));
    }

    gui::push_style_var_v(gui::VAR_FRAME_PADDING, CHIP_PADDING);
    gui::push_style_color(gui::COL_BUTTON, gui::v4(0.0, 0.0, 0.0, 0.0));
    let pressed = gui::button(&format!("{icon}##{id}"));

    // With another chip's popup open, the click that closes it opens this one too (no second click needed); a click on the chip whose popup
    // is open only closes it, as before.
    let through = gui::is_mouse_clicked(0) && !gui::is_item_hovered() && gui::is_item_hovered_through_popup();
    let own = LAST_CHIP.with(|l| *l.borrow() == id);
    let clicked = pressed || (through && !own);
    if clicked {
        LAST_CHIP.with(|l| id.clone_into(&mut l.borrow_mut()));
    } else if through && own {
        LAST_CHIP.with(|l| l.borrow_mut().clear());
    }
    gui::pop_style_color(1);
    gui::pop_style_var(1);
    if on {
        gui::pop_style_color(1);
    }

    if gui::is_item_hovered() {
        gui::set_tooltip(tip);
    }

    clicked
}

/// The chips at the top right of the image (`origin`, `size`), beside the compass when the row (the tool's chips too) fits, under it
/// otherwise.
pub(crate) fn draw(e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
    sync_pins(e);
    let vp = &e.viewport;
    let row = vp.chips_width + if vp.tool_chips_width > 0.0 { 4.0 + vp.tool_chips_width } else { 0.0 };
    let compass_right = origin.x + size.x * 0.5 + (size.x - 16.0).min(360.0) * 0.5;
    e.viewport.chips_top = if !vp.show_compass || origin.x + size.x - 8.0 - row - 8.0 >= compass_right { 6.0 } else { 58.0 };
    e.viewport.tool_chips_width = 0.0;

    gui::set_cursor_screen_pos(gui::v2(origin.x + size.x - e.viewport.chips_width - 8.0, origin.y + e.viewport.chips_top));
    gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
    let gizmo = e.with_active_tool(|t, _| t.uses_gizmo()).unwrap_or(true);
    if gui::begin_pill("##viewchips") {
        if gizmo {
            draw_snap_chip(e);
            gui::same_line_touching();
        }

        draw_camera_chip(e);
    }

    gui::end_child();
    let (lo, hi) = gui::item_rect();
    e.viewport.chips_width = hi.x - lo.x;
    gui::pop_style_color(1);
}

/// The viewport's mode strip, a vertical pill at the image's left edge (`origin`, `size`), under the tool's chips there: what the left
/// mouse does (Select / Move / Rotate / Scale, 1 to 4), the gizmo's coordinates (Global / Local, L), then the tool's own modes
/// (`Tool::viewport_modes`). A tool with nothing to move has none (`Tool::uses_gizmo`).
pub(crate) fn draw_mode_strip(e: &mut Editor, origin: gui::Vec2, size: gui::Vec2) {
    const TOP: f32 = 100.0;
    if size.y < TOP + 160.0 || !e.with_active_tool(|t, _| t.uses_gizmo()).unwrap_or(true) {
        return;
    }

    gui::set_cursor_screen_pos(gui::v2(origin.x + 8.0, origin.y + TOP));
    gui::push_style_color(gui::COL_CHILD_BG, theme::v4(theme::pill_background()));
    if gui::begin_pill("##modestrip") {
        // Whether one of the tool's modes is on is the last frame's (its chips are drawn after these).
        let tool_mode = e.viewport.tool_mode_on;
        for (g, (icon, name)) in
            [(icons::MOUSE_POINTER_2, "Select"), (icons::MOVE, "Move"), (icons::ROTATE_3D, "Rotate"), (icons::SCALE_3D, "Scale")]
                .iter()
                .enumerate()
        {
            let mode = crate::viewport::GizmoMode::from_index(g);
            let on = !tool_mode && e.viewport.gizmo == mode;
            let tip = format!("{name} ({}){}", g + 1, if tool_mode { "\nLeaves the brush" } else { "" });
            if chip(on, icon, &format!("gizmo{g}"), &tip) {
                e.viewport.gizmo = mode;
                e.with_active_tool(|t, e| t.leave_mode(e));
            }
        }

        let local = e.viewport.local_coordinates;
        let tip = if local {
            "Local coordinates (L): the move and rotate gizmo's axes and the Inspector's position and orientation are the parent's (the group, \
             prefab or layer the item is in), as the file holds them. Click: global"
        } else {
            "Global coordinates (L): the move and rotate gizmo's axes and the Inspector's position and orientation are the world's. Click: local \
             (relative to the group, prefab or layer the item is in)"
        };
        gui::separator();
        if chip(local, if local { icons::BOX } else { icons::GLOBE }, "coords", tip) {
            e.viewport.local_coordinates = !local;
        }

        let on = e.with_active_tool(|t, e| t.viewport_modes(e)).unwrap_or(false);
        e.viewport.tool_mode_on = on;
    }

    gui::end_child();
    gui::pop_style_color(1);
}

fn draw_camera_chip(e: &mut Editor) {
    let (mode, game) = (e.viewport.mode(), e.viewport.game_view);
    let tip = format!(
        "Camera: {}, {} view\nClick: the editor or game view, the camera mode and its options, the saved views",
        mode.label(),
        if game { "game" } else { "editor" },
    );

    if chip(game, icons::CAMERA, "camerachip", &tip) {
        gui::open_popup("camerachip");
    }

    if !begin_chip_popup("camerachip") {
        return;
    }

    gui::text_disabled("View");
    for (on, name, tip) in [
        (false, "Editor view", "The scene with the editor's markers, polygons, grid, selection outline and gizmo."),
        (true, "Game view", "The scene as the game shows it: no markers, polygons, grid, selection outline or gizmo."),
    ] {
        if gui::radio_button(&format!("{name}##camerachip"), e.viewport.game_view == on) {
            e.viewport.game_view = on;
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(tip);
        }
    }

    // The editor view's fog (a deviation from the game's look: from high over a map the weather's fog washes everything out).
    let mut fog = e.viewport.fog;
    if e.viewport.game_view {
        gui::begin_disabled(true);
    }

    if gui::slider_float("Fog (editor view)##camerachip", &mut fog, 0.0, 1.0, "%.2f") {
        e.viewport.fog = fog;
    }

    if e.viewport.game_view {
        gui::end_disabled();
    }

    if gui::is_item_hovered() {
        gui::set_tooltip(
            "How much of the weather's fog the editor view draws (1: as the game does). Thinner fog shows a map from high up; the game view always has the game's fog.",
        );
    }

    gui::separator_text("Camera");
    for m in CameraMode::ALL {
        if gui::radio_button(&format!("{}##camerachip", m.label()), mode == m) && mode != m {
            e.set_camera_mode(m);
        }
    }

    // Saved once a slider is let go (Editor::draw_menu_bar).
    gui::separator();
    let o = &mut e.viewport.camera_options;
    gui::checkbox("Respect ground##camerachip", &mut o.respect_ground);
    gui::checkbox("Respect collisions (bounding boxes)##camerachip", &mut o.respect_collisions);
    gui::set_next_item_width(160.0);
    gui::slider_float("Smoothing##camerachip", &mut o.smoothing, 0.0, 1.0, "%.2f");
    gui::set_next_item_width(160.0);
    let campaign = e.scene.campaign;
    gui::slider_float("Ground clearance##camerachip", &mut o.ground_clearance, 0.0, 10.0, if campaign { "%.1f units" } else { "%.1f m" });
    if gui::is_item_hovered() {
        gui::set_tooltip(
            "How far above the ground the camera stays. On a battle map in metres; on a campaign map in the campaign world's units (the game's \
             campaign camera comes no closer than 9 of them), so that the same value keeps the ground clear on both.",
        );
    }
    gui::checkbox("Edge scrolling##camerachip", &mut e.viewport.edge_scroll);

    e.with_active_tool(|t, e| t.camera_chip(e));
    end_chip_popup();
}

fn draw_snap_chip(e: &mut Editor) {
    let tool = e.with_active_tool(|t, e| t.snapping(e)).flatten();
    let gizmo = e.viewport.snap;
    let mut tip = format!("Snapping: {}", if gizmo { "the gizmo's steps" } else { "the gizmo's steps off" });
    if let Some(t) = &tool {
        tip.push_str(&format!(", {t}"));
    }

    tip.push_str("\nClick: the gizmo's steps and the tool's snapping");
    if chip(gizmo || tool.is_some(), icons::MAGNET, "snapchip", &tip) {
        gui::open_popup("snapchip");
    }

    if !begin_chip_popup("snapchip") {
        return;
    }

    gui::separator_text("Gizmo");
    gui::checkbox("Steps##snapchip", &mut e.viewport.snap);
    if gui::is_item_hovered() {
        gui::set_tooltip(GIZMO_STEP_TIP);
    }

    if e.viewport.snap {
        let vp = &mut e.viewport;
        gui::set_next_item_width(120.0);
        gui::drag_float("move step (m)##snapchip", &mut vp.snap_move, 0.1, 0.01, 100.0, "%.2f");
        gui::set_next_item_width(120.0);
        gui::drag_float("turn step (deg)##snapchip", &mut vp.snap_angle, 1.0, 1.0, 180.0, "%.1f");
        gui::set_next_item_width(120.0);
        gui::drag_float("scale step##snapchip", &mut vp.snap_scale, 0.01, 0.01, 10.0, "%.2f");
    }

    e.with_active_tool(|t, e| t.snap_chip(e));
    end_chip_popup();
}
