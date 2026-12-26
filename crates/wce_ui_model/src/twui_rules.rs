//! The rules a `.twui.xml` layout's components, pictures and list items are placed and resized by, without a document: docking, a child's and
//! a picture's size when what holds them is drawn at another size, lists, and the values attributes are written in. From the game's
//! executable (1.7.2.0), but for `dock_info`; `crate::twui_layout` applies them.

const ENGINE_DOCK: [&str; 19] = [
    "None",
    "Top Left",
    "Top Center",
    "Top Right",
    "Center Left",
    "Center",
    "Center Right",
    "Bottom Left",
    "Bottom Center",
    "Bottom Right",
    "Top Left External",
    "Top Center External",
    "Top Right External",
    "Center Left External",
    "Center External",
    "Center Right External",
    "Bottom Left External",
    "Bottom Center External",
    "Bottom Right External",
];

/// The game's value of a docking name (unknown: None).
fn dock_index(name: Option<&str>) -> usize {
    name.and_then(|n| ENGINE_DOCK.iter().position(|d| *d == n)).unwrap_or(0)
}

/// Top-left of a `w` x `h` box docked into a `pw` x `ph` parent, before the dock offset; None for None.
pub(crate) fn dock_cell(dock: Option<&str>, pw: f32, ph: f32, w: f32, h: f32) -> Option<(f32, f32)> {
    let d = dock_index(dock) as i32;
    let u = d - 1;
    if u < 0 {
        return None;
    }

    let v = if u > 8 { d - 10 } else { u };
    let (col, row) = ((v % 3) as f32, (v / 3) as f32);
    let (x, y) = if u < 9 || u == 13 {
        (pw * 0.5 * col - w * 0.5 * col, ph * 0.5 * row - h * 0.5 * row)
    } else {
        ((col - 2.0) * w * 0.5 + pw * 0.5 * col, (row - 2.0) * h * 0.5 + ph * 0.5 * row)
    };
    Some((x.trunc(), y.trunc()))
}

/// Round half away from zero (the state's SetSize).
pub(crate) fn round_away(v: f32) -> f32 {
    (v + if v > 0.0 { 0.5 } else { -0.5 }).trunc()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EngineImage {
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) ox: f32,
    pub(crate) oy: f32,
    pub(crate) dockpoint: Option<String>,
    pub(crate) dock_offset: (f32, f32),
    pub(crate) can_resize_w: bool,
    pub(crate) can_resize_h: bool,
    pub(crate) relative: bool,
    pub(crate) aspect_locked: bool,
}

fn image_set_size(img: &EngineImage, mut w: f32, mut h: f32) -> EngineImage {
    if img.aspect_locked && img.can_resize_w && img.can_resize_h {
        if h != img.h {
            w = (img.w / img.h) * h;
        } else {
            h = (img.h / img.w) * w;
        }
    }

    EngineImage {
        w: if img.can_resize_w && w != img.w { w.max(1.0) } else { img.w },
        h: if img.can_resize_h && h != img.h { h.max(1.0) } else { img.h },
        ..img.clone()
    }
}

/// A state drawn at another size than its own: its images scale (or grow by the delta when relative) and docked ones re-dock.
pub(crate) fn resize_state_images(images: &[EngineImage], from_w: f32, from_h: f32, to_w: f32, to_h: f32) -> Vec<EngineImage> {
    let (nw, nh) = (round_away(to_w), round_away(to_h));
    if !(nw > 0.0 && nh > 0.0) || (nw == from_w && nh == from_h) {
        return images.to_vec();
    }

    let fx = if from_w != 0.0 { nw / from_w } else { 1.0 };
    let fy = if from_h != 0.0 { nh / from_h } else { 1.0 };
    images
        .iter()
        .map(|img| {
            let w = if img.relative {
                nw - from_w + img.w
            } else if img.can_resize_w {
                img.w * fx
            } else {
                img.w
            };
            let h = if img.relative {
                nh - from_h + img.h
            } else if img.can_resize_h {
                img.h * fy
            } else {
                img.h
            };
            let mut r = image_set_size(img, w, h);
            if let Some((cx, cy)) = dock_cell(r.dockpoint.as_deref(), nw, nh, r.w, r.h) {
                r.ox = cx + r.dock_offset.0;
                r.oy = cy + r.dock_offset.1;
            }

            r
        })
        .collect()
}

pub(crate) struct ResizeFlags {
    pub(crate) horizontal: bool,
    pub(crate) vertical: bool,
    pub(crate) relative: bool,
    pub(crate) aspect_locked: bool,
}

/// The size a child takes when its parent goes from `from` to `to` (UIComponent Resize).
pub(crate) fn child_resize(child: (f32, f32), f: &ResizeFlags, from: (f32, f32), to: (f32, f32)) -> (f32, f32) {
    if from == to {
        return child;
    }

    let mut w = if f.relative {
        child.0 + (to.0 - from.0)
    } else if from.0 > 0.0 {
        child.0 * (to.0 / from.0)
    } else {
        child.0
    };
    let mut h = if f.relative {
        child.1 + (to.1 - from.1)
    } else if from.1 > 0.0 {
        child.1 * (to.1 / from.1)
    } else {
        child.1
    };
    let changes = (w != child.0 && f.horizontal) || (h != child.1 && f.vertical);
    if !changes {
        return child;
    }

    if !f.horizontal {
        w = child.0;
    }

    if !f.vertical {
        h = child.1;
    }

    if f.aspect_locked {
        if !f.horizontal || !f.vertical {
            return child;
        }

        if h == child.1 {
            h = (child.1 / child.0) * w;
        } else {
            w = (child.0 / child.1) * h;
        }
    }

    let (rw, rh) = (round_away(w), round_away(h));
    if rw > 0.0 && rh > 0.0 { (rw, rh) } else { child }
}

pub(crate) struct ListParams {
    pub(crate) horizontal: bool,
    pub(crate) spacing: (f32, f32),
    pub(crate) margins: (f32, f32),
    pub(crate) secondary_margins: (f32, f32),
    pub(crate) items_per_row: i32,
    pub(crate) cross_align: Option<String>,
    pub(crate) skew_angle: i32,
}

/// List / HorizontalList placement (the game's Layout): each item's offset in the container. Not applied: `sizetocontent`, `max_length`,
/// `min_dimensions` and `equal_spacing_size`, the attributes that change the list's own size or spread its items over it.
pub(crate) fn list_layout(items: &[(f32, f32, (f32, f32))], container: (f32, f32), p: &ListParams) -> Vec<(f32, f32)> {
    let t = |a: (f32, f32)| if p.horizontal { (a.1, a.0) } else { a };
    let sp = t(p.spacing);
    let per_row = p.items_per_row.max(0) as usize;
    let tan_skew = if p.skew_angle != 0 { (p.skew_angle as f32).to_radians().tan() } else { 0.0 };
    let (mut cx, mut cy) = (p.secondary_margins.0, p.margins.0);
    let mut row_max: f32 = 0.0;
    let mut pos = vec![];
    let dims: Vec<(f32, f32)> = items.iter().map(|it| t((it.0, it.1))).collect();
    for (i, it) in items.iter().enumerate() {
        let (w, h) = dims[i];
        let d = t(it.2);
        pos.push((cx + d.0, cy + d.1));
        let end_of_row = per_row == 0 || (i + 1) % per_row == 0 || i == items.len() - 1;
        if !end_of_row {
            cx += w + sp.0;
            row_max = row_max.max(h.trunc());
        } else {
            cy += row_max.max(h.trunc()) + sp.1;
            cx = p.secondary_margins.0;
            if tan_skew != 0.0 {
                cx += round_away(tan_skew * cy);
            }

            row_max = 0.0;
        }
    }

    let (aw, _) = t(container);
    let want = match p.cross_align.as_deref() {
        Some("Center") => 1,
        Some(a) if a == if p.horizontal { "Bottom" } else { "Right" } => 2,
        _ => 0,
    };
    if want != 0 && per_row <= 1 {
        for (i, q) in pos.iter_mut().enumerate() {
            let w = dims[i].0;
            q.0 = if want == 1 {
                round_away(aw * 0.5 - w * 0.5 - p.secondary_margins.1) + q.0
            } else {
                round_away(aw - w - (q.0 - p.secondary_margins.0) - p.secondary_margins.1)
            };
        }
    }

    pos.into_iter().map(t).collect()
}

/// RadialList placement: the centre of each of `count` items from the list's centre, `step` radians apart from `start` on (an angle grows
/// against the clock, y is up in it; `clockwise="true"` goes the other way).
pub(crate) fn radial_layout(count: usize, radius: f32, start: f32, step: f32, clockwise: bool) -> Vec<(f32, f32)> {
    let step = if clockwise { -step } else { step };
    (0..count).map(|i| start + i as f32 * step).map(|a| (radius * a.cos(), -radius * a.sin())).collect()
}

/// Position after a re-dock: None keeps `offset`, any other docking is trunc(cell) + `dock_offset`.
pub(crate) fn redock_offset(
    docking: Option<&str>,
    offset: (f32, f32),
    dock_offset: (f32, f32),
    parent: (f32, f32),
    own: (f32, f32),
) -> (f32, f32) {
    match dock_cell(docking, parent.0, parent.1, own.0, own.1) {
        Some((x, y)) => (x + dock_offset.0, y + dock_offset.1),
        None => offset,
    }
}

/// The number an attribute's text starts with (`24px`: 24); None for none, or one that is not finite (`1e999`).
pub(crate) fn leading_number(s: &str) -> Option<f32> {
    let s = s.trim_start();
    let mut end = 0;
    let b = s.as_bytes();
    let mut seen_digit = false;
    let mut seen_dot = false;
    let mut seen_e = false;
    while end < b.len() {
        let c = b[end];
        let ok = match c {
            b'0'..=b'9' => {
                seen_digit = true;
                true
            }
            b'+' | b'-' => end == 0 || matches!(b[end - 1], b'e' | b'E'),
            b'.' if !seen_dot && !seen_e => {
                seen_dot = true;
                true
            }
            b'e' | b'E' if seen_digit && !seen_e => {
                seen_e = true;
                true
            }
            _ => false,
        };
        if !ok {
            break;
        }

        end += 1;
    }

    let mut t = &s[..end];
    while !t.is_empty() && t.parse::<f32>().is_err() {
        t = &t[..t.len() - 1];
    }

    t.parse().ok().filter(|v: &f32| v.is_finite())
}

/// The other versions' docking: the point of the parent (as fractions of its size), and `h` or `v` for one outside of it.
pub(crate) fn dock_info(docking: Option<&str>) -> (f32, f32, Option<char>) {
    let Some(d) = docking.filter(|d| *d != "None") else { return (0.0, 0.0, None) };
    let hf = if d.contains("Right") {
        1.0
    } else if d.contains("Left") {
        0.0
    } else if d.contains("Center") {
        0.5
    } else {
        0.0
    };
    let vf = if d.contains("Bottom") {
        1.0
    } else if d.contains("Top") {
        0.0
    } else if d.contains("Center") {
        0.5
    } else {
        0.0
    };
    let ext = if d.contains("External") {
        if d.contains("Left") || d.contains("Right") {
            Some('h')
        } else if d.contains("Top") || d.contains("Bottom") {
            Some('v')
        } else {
            None
        }
    } else {
        None
    };
    (hf, vf, ext)
}

/// `#RRGGBBAA` (or `#RRGGBB`) as RGBA; white when unreadable.
pub(crate) fn parse_colour(s: Option<&str>) -> [u8; 4] {
    let Some(h) = s.map(|s| s.trim().trim_start_matches('#')) else { return [255; 4] };
    let byte = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
    match h.len() {
        8 => [byte(0), byte(2), byte(4), byte(6)].iter().map(|b| b.unwrap_or(255)).collect::<Vec<_>>().try_into().unwrap_or([255; 4]),
        6 => [byte(0).unwrap_or(255), byte(2).unwrap_or(255), byte(4).unwrap_or(255), 255],
        _ => [255; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_cells_as_the_game() {
        assert_eq!(dock_cell(Some("None"), 100.0, 50.0, 10.0, 10.0), None);
        assert_eq!(dock_cell(Some("Top Left"), 100.0, 50.0, 10.0, 10.0), Some((0.0, 0.0)));
        assert_eq!(dock_cell(Some("Center"), 100.0, 50.0, 10.0, 10.0), Some((45.0, 20.0)));
        assert_eq!(dock_cell(Some("Bottom Right"), 100.0, 50.0, 10.0, 10.0), Some((90.0, 40.0)));
        assert_eq!(dock_cell(Some("Center Right External"), 100.0, 50.0, 10.0, 10.0), Some((100.0, 20.0)));
        assert_eq!(dock_cell(Some("Top Center External"), 100.0, 50.0, 10.0, 10.0), Some((45.0, -10.0)));
        assert_eq!(round_away(2.5), 3.0);
        assert_eq!(round_away(-2.5), -3.0);
    }

    #[test]
    fn numbers_of_attributes() {
        assert_eq!(leading_number("24.00"), Some(24.0));
        assert_eq!(leading_number(" -3.5px"), Some(-3.5));
        assert_eq!(leading_number("abc"), None);
        assert_eq!(leading_number("1e999"), None);
        assert_eq!(parse_colour(Some("#000000FF")), [0, 0, 0, 255]);
        assert_eq!(parse_colour(Some("#FF481080")), [255, 0x48, 0x10, 0x80]);
    }

    #[test]
    fn lists_stack_with_spacing_and_margins() {
        let p = ListParams {
            horizontal: false,
            spacing: (0.0, 5.0),
            margins: (10.0, 0.0),
            secondary_margins: (2.0, 0.0),
            items_per_row: 1,
            cross_align: None,
            skew_angle: 0,
        };
        let items = [(50.0, 20.0, (0.0, 0.0)), (50.0, 30.0, (3.0, 0.0)), (50.0, 10.0, (0.0, 0.0))];
        assert_eq!(list_layout(&items, (100.0, 200.0), &p), [(2.0, 10.0), (5.0, 35.0), (2.0, 70.0)]);
        let h = ListParams { horizontal: true, spacing: (4.0, 0.0), margins: (0.0, 0.0), secondary_margins: (0.0, 0.0), ..p };
        assert_eq!(list_layout(&[(10.0, 5.0, (0.0, 0.0)), (20.0, 5.0, (0.0, 0.0))], (100.0, 20.0), &h), [(0.0, 0.0), (14.0, 0.0)]);
    }

    /// `tech_panel`'s list (radius 48.5, 39 degrees apart from -140 on, `clockwise="true"`) and `building_browser_panel`'s (from 140 on,
    /// without the attribute): the angles at which the game's files have the items.
    #[test]
    fn radial_lists_go_against_the_clock_unless_told() {
        let angles = |start: f32, clockwise| -> Vec<i32> {
            let at = radial_layout(3, 48.5, start.to_radians(), 0.680_678_4, clockwise);
            at.iter().map(|(x, y)| (-y).atan2(*x).to_degrees().rem_euclid(360.0).round() as i32).collect()
        };
        assert_eq!(angles(-140.0, true), [220, 181, 142]);
        assert_eq!(angles(140.0, false), [140, 179, 218]);
    }
}
