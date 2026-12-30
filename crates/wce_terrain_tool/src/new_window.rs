//! The window that asks what a new thing of the campaign's start is to be: opened by a button of the Campaign page, closed by *Place on
//! the map*, after which a click on the map puts it there. Until then the page's button stops it.

use wce_editor::{gui, icons, styled};

const WIDTH: f32 = 440.0;

/// What the page's button and the window say.
pub struct Texts {
    pub title: &'static str,

    /// On the page's button, and its tooltip.
    pub button: &'static str,
    pub tip: &'static str,

    /// On the page's button while the click is awaited.
    pub waiting: &'static str,

    /// The tooltip of *Place on the map*.
    pub place: &'static str,
}

#[derive(Default)]
pub struct NewWindow {
    /// Nothing in it was being written or picked the frame before: Esc is the window's.
    idle: bool,
}

impl NewWindow {
    /// The page's button and the window it opens, with its `rows`. `ready`: it can be placed already. Whether to start placing (true) or to
    /// stop it.
    pub fn draw(&mut self, texts: &Texts, placing: bool, ready: bool, rows: impl FnOnce()) -> Option<bool> {
        let width = gui::content_region_avail().x;
        if placing {
            let label = format!("{}  {} (stop)", icons::CROSSHAIR, texts.waiting);
            return styled::primary_button(&label, width, true, "Stops placing it. So does Esc").then_some(false);
        }
        if styled::primary_button(&format!("{}  {}...", icons::PLUS, texts.button), width, true, texts.tip) {
            gui::open_popup(texts.title);
        }

        gui::set_next_window_size(gui::v2(WIDTH, 0.0), gui::COND_ALWAYS);
        let mut open = true;
        if !gui::begin_popup_modal(texts.title, Some(&mut open), gui::WINDOW_NO_SAVED_SETTINGS | gui::WINDOW_NO_RESIZE) {
            self.idle = false;
            return None;
        }
        rows();
        gui::separator();
        let half = (gui::content_region_avail().x - gui::item_spacing().x) / 2.0;
        let place = styled::primary_button(&format!("{}  Place on the map", icons::CROSSHAIR), half, ready, texts.place);
        gui::same_line();
        let cancel = styled::wide_button("Cancel", half, true, "") || self.idle && gui::is_key_pressed(gui::KEY_ESCAPE, false);
        self.idle = gui::is_window_focused_with_children() && !gui::is_any_item_active();
        if place || cancel || !open {
            gui::close_current_popup();
        }
        gui::end_popup();
        place.then_some(true)
    }
}
