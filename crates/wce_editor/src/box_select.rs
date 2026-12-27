//! The selection box a tool draws over the viewport: a left drag that starts off everything (`Tool::left_drag_selects`), or its shortcut
//! and then a drag. The tool says what lies in it; Shift adds that to the selection and Ctrl takes it away.

use std::collections::HashSet;
use std::hash::Hash;

use crate::tool::ViewportEventKind;
use crate::{gui, theme};

/// The box: armed by the shortcut or a drag, a rectangle once the drag started (image pixels: the press and where the mouse is).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxSelect {
    pub armed: bool,
    from: Option<(i32, i32)>,
    to: (i32, i32),
}

/// What a box took in when it was let go: image pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    lo: (f32, f32),
    hi: (f32, f32),
}

/// What a mouse event was to the box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Not its own.
    Passed,
    Taken,
    Done(Area),
}

impl Area {
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.lo.0 && x <= self.hi.0 && y >= self.lo.1 && y <= self.hi.1
    }
}

impl BoxSelect {
    /// The next drag draws it.
    pub fn arm(&mut self) {
        *self = Self { armed: true, ..Self::default() };
    }

    /// Armed by its shortcut: the press starts the rectangle, the drag stretches it, the release lets it go.
    pub fn input(&mut self, kind: ViewportEventKind, x: i32, y: i32) -> Step {
        if !self.armed {
            return Step::Passed;
        }

        match kind {
            ViewportEventKind::Press => {
                self.from.get_or_insert((x, y));
                self.to = (x, y);
                Step::Taken
            }
            ViewportEventKind::Drag => {
                self.to = (x, y);
                Step::Taken
            }
            ViewportEventKind::Release => match self.from {
                Some(from) => {
                    *self = Self::default();
                    Step::Done(Area { lo: (from.0.min(x) as f32, from.1.min(y) as f32), hi: (from.0.max(x) as f32, from.1.max(y) as f32) })
                }
                None => Step::Passed,
            },
            _ => Step::Passed,
        }
    }

    /// A left drag's (`Tool::box_drag`): what it took in once it is let go.
    pub fn drag(&mut self, from: (i32, i32), to: (i32, i32), done: bool) -> Option<Area> {
        *self = Self { armed: true, from: Some(from), to };
        match done.then(|| self.input(ViewportEventKind::Release, to.0, to.1)) {
            Some(Step::Done(area)) => Some(area),
            _ => None,
        }
    }

    /// The rectangle over the viewport's image.
    pub fn draw(&self, origin: gui::Vec2) {
        let Some(from) = self.from.filter(|_| self.armed) else { return };
        let density = gui::io().DisplayFramebufferScale.x.max(1e-3);
        let at = |p: (i32, i32)| gui::v2(origin.x + p.0 as f32 / density, origin.y + p.1 as f32 / density);
        let (a, b) = (at(from), at(self.to));
        let (lo, hi) = (gui::v2(a.x.min(b.x), a.y.min(b.y)), gui::v2(a.x.max(b.x), a.y.max(b.y)));
        let dl = gui::window_draw_list();
        let h = theme::palette().highlight;
        dl.rect_filled(lo, hi, gui::col32((h[0] * 255.0) as u8, (h[1] * 255.0) as u8, (h[2] * 255.0) as u8, 40), 0.0);
        dl.rect(lo, hi, theme::u32(h), 0.0, 1.0);
    }
}

/// The selection a box leaves of what was selected (`now`): what is `inside` it, added to that with Shift, taken off it with Ctrl.
pub fn boxed<T: Copy + Eq + Hash>(now: Vec<T>, inside: Vec<T>, shift: bool, ctrl: bool) -> Vec<T> {
    if ctrl {
        let gone: HashSet<T> = inside.into_iter().collect();
        return now.into_iter().filter(|x| !gone.contains(x)).collect();
    }

    let mut seen = HashSet::new();
    let kept = if shift { now } else { vec![] };
    kept.into_iter().chain(inside).filter(|x| seen.insert(*x)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_drawn_and_let_go() {
        let mut b = BoxSelect::default();
        assert_eq!(b.input(ViewportEventKind::Press, 5, 5), Step::Passed);
        b.arm();
        assert_eq!(b.input(ViewportEventKind::Release, 5, 5), Step::Passed);
        assert_eq!(b.input(ViewportEventKind::Press, 50, 10), Step::Taken);
        assert_eq!(b.input(ViewportEventKind::Drag, 30, 20), Step::Taken);
        let Step::Done(area) = b.input(ViewportEventKind::Release, 20, 40) else { panic!("not let go") };
        assert!(area.contains((20.0, 10.0)) && area.contains((35.0, 25.0)) && !area.contains((51.0, 25.0)));
        assert!(!b.armed);
        assert_eq!(b.drag((0, 0), (9, 9), false), None);
        assert!(b.drag((0, 0), (9, 9), true).is_some_and(|a| a.contains((9.0, 0.0))));
    }

    #[test]
    fn shift_adds_and_ctrl_takes_away() {
        assert_eq!(boxed(vec![1, 2], vec![2, 3, 3], false, false), [2, 3]);
        assert_eq!(boxed(vec![1, 2], vec![2, 3], true, false), [1, 2, 3]);
        assert_eq!(boxed(vec![1, 2], vec![2, 3], false, true), [1]);
    }
}
