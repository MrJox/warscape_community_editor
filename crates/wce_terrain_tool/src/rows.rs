//! The panels' rows: a label column and the control over the rest of the width.

use wce_editor::{gui, styled};

fn value(label: &str, tip: &str) -> String {
    styled::row(label, tip);
    gui::set_next_item_width(-1.0);
    format!("##{label}")
}

pub fn float(label: &str, tip: &str, v: &mut f32, lo: f32, hi: f32, format: &str) -> bool {
    let id = value(label, tip);
    gui::slider_float(&id, v, lo, hi, format)
}

pub fn int(label: &str, tip: &str, v: &mut i32, lo: i32, hi: i32) -> bool {
    let id = value(label, tip);
    gui::slider_int(&id, v, lo, hi)
}

pub fn choice(label: &str, tip: &str, v: &mut i32, options: &[&str]) -> bool {
    let id = value(label, tip);
    gui::combo(&id, v, options)
}

/// A switch over the panel's whole width.
pub fn switch(label: &str, tip: &str, on: &mut bool) -> bool {
    let clicked = styled::toggle_chip(label, label, *on, gui::content_region_avail().x, tip);
    if clicked {
        *on = !*on;
    }
    clicked
}
