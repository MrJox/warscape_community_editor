//! The inspector framework. A document describes the properties of one of its items by calling an [`Inspector`]; the ImGui implementation draws
//! widgets, tests use a recording one. Every property has a stable [`PropertyPath`] {document, item, field}: edits, undo entries and the future
//! Cinematic editor's animation tracks all name properties this way.

use std::fmt;

use wce_scene::render_scene::DocumentId;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct PropertyPath {
    pub doc: DocumentId,
    pub item: u64,
    pub field: String,
}

impl fmt::Display for PropertyPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.doc, self.item, self.field)
    }
}

/// The item an inspector is describing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InspectTarget {
    pub doc: DocumentId,
    pub item: u64,
}

/// A square of [`Inspector::sketch`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SketchSquare {
    pub centre: [f32; 2],
    pub side: f32,
    pub tone: SketchTone,

    /// Drawn with a warning outline (the game changes it).
    pub warn: bool,

    /// Written in it, and its tooltip.
    pub label: String,
    pub tip: String,
}

/// How a [`SketchSquare`] is filled: the theme's accent, its text colour, its dim colour, or only an outline (off).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SketchTone {
    #[default]
    Accent,
    Text,
    Dim,
    Off,
}

pub trait Inspector {
    fn target(&self) -> InspectTarget;
    fn set_target(&mut self, target: InspectTarget);

    fn begin(&mut self, doc: DocumentId, item: u64) {
        self.set_target(InspectTarget { doc, item });
    }

    fn path(&self, field: &str) -> PropertyPath {
        let t = self.target();
        PropertyPath { doc: t.doc, item: t.item, field: field.to_owned() }
    }

    fn section(&mut self, title: &str);

    /// A section that can be folded: its title (what follows `##` is only its identity), and whether its rows are drawn (false: the
    /// caller skips them). Open by default; an inspector that cannot fold draws `section` and says true.
    fn open_section(&mut self, title: &str) -> bool {
        self.section(title.split("##").next().unwrap_or(title));
        true
    }

    /// Positions and rotations relative to the item's parent (its group, prefab or layer), as the file holds them; false: in the world. The
    /// editor's Inspector follows the toolbar's Global / Local; the ones that dump or test the rows keep the file's.
    fn local_coordinates(&self) -> bool {
        true
    }

    /// Marks the rows that follow of these fields (a field also marks its parts, `flags` marks `flags.visible`), each with a note: a
    /// prefab reference's overrides, with the prefab's value. The ImGui inspector draws their labels in the warning colour, the note as their
    /// tooltip. Until the target changes.
    fn mark_fields(&mut self, marks: Vec<(String, String)>) {
        let _ = marks;
    }

    /// A checkbox that shows a value and cannot be changed (greyed out in the ImGui inspector).
    fn disabled_bool(&mut self, field: &str, label: &str, v: bool) {
        self.text(field, label, if v { "true" } else { "false" });
    }

    /// Three numbers that show a value and cannot be changed (greyed out in the ImGui inspector).
    fn disabled_float3(&mut self, field: &str, label: &str, v: [f32; 3]) {
        self.text(field, label, &format!("{}, {}, {}", v[0], v[1], v[2]));
    }

    /// A tooltip for the next row (its label and its widget): what the property does. The ImGui inspector shows it on hover.
    fn hint(&mut self, text: &str) {
        let _ = text;
    }

    /// The next row's label is drawn dim: the value shown is a default the file does not hold (yet).
    fn dim_next(&mut self) {}

    /// The next row's widget leaves room after it for `n` of [`Self::row_buttons`]' icon buttons, so that buttons drawn only some of the
    /// time (a revert button while the value is edited) do not move or squeeze it.
    fn reserve_row_buttons(&mut self, n: usize) {
        let _ = n;
    }

    /// The printf format of the next float row (`%.6g`: as the file writes it); the default is three decimals.
    fn format_next(&mut self, format: &str) {
        let _ = format;
    }

    /// A note on a line of its own, in the warning colour, wrapped to the panel: why the button above is greyed out, and the like.
    fn warning_note(&mut self, text: &str) {
        let _ = text;
    }

    /// A button, greyed out when not `enabled`; true when it was clicked.
    fn button(&mut self, field: &str, label: &str, enabled: bool) -> bool {
        let _ = (field, label, enabled);
        false
    }

    /// A row of buttons side by side, sharing the value column's width (each `(field, label, tooltip, enabled)`). The one clicked.
    fn wide_buttons(&mut self, buttons: &[(&str, &str, &str, bool)]) -> Option<usize> {
        let clicked = buttons.iter().map(|&(field, label, _, enabled)| self.button(field, label, enabled)).collect::<Vec<_>>();
        clicked.iter().position(|&c| c)
    }

    /// Buttons on the line of the last row, after its field, then `note`: each `(field, icon, tooltip, enabled)`. The one clicked.
    fn row_buttons(&mut self, buttons: &[(&str, &str, &str, bool)], note: &str) -> Option<usize> {
        let _ = note;
        let clicked = buttons.iter().map(|&(field, _, tip, enabled)| self.button(field, tip, enabled)).collect::<Vec<_>>();
        clicked.iter().position(|&c| c)
    }

    /// Read-only.
    fn text(&mut self, field: &str, label: &str, value: &str);

    /// The `edit_*` calls return true on every frame the value changed (a drag produces many); `gesture_ended` is true once, on the frame the
    /// drag or typing ends, which is where merged commands are closed (`History::break_merge`). The usual speed and range of `edit_float` are
    /// 0.1 and +-1e9; of `edit_float3` 0.1, of `edit_float2` 0.01 and of `edit_int` 0.2.
    fn edit_float(&mut self, field: &str, label: &str, v: &mut f32, speed: f32, lo: f32, hi: f32) -> bool;
    fn edit_float3(&mut self, field: &str, label: &str, v: &mut [f32; 3], speed: f32) -> bool;
    fn edit_float2(&mut self, field: &str, label: &str, v: &mut [f32; 2], speed: f32) -> bool;
    fn edit_int(&mut self, field: &str, label: &str, v: &mut i64, speed: f32) -> bool;

    /// One to three numbers of several items at once (TEd's grid with several selected): a number marked in `mixed` differs between them and
    /// shows `??` (the ImGui inspector) until one is typed; one not marked is the value they share. Returns which numbers were changed this
    /// frame (each is then set on every item, the others kept as each one has them). The default draws `edit_float` / `edit_float2` /
    /// `edit_float3` with the values given.
    fn edit_floats_mixed(&mut self, field: &str, label: &str, v: &mut [f32], mixed: &[bool], speed: f32) -> Vec<bool> {
        let _ = mixed;
        let before = v.to_vec();
        let changed = match v {
            [x] => self.edit_float(field, label, x, speed, -1.0e9, 1.0e9),
            [x, y] => {
                let mut a = [*x, *y];
                let c = self.edit_float2(field, label, &mut a, speed);
                (*x, *y) = (a[0], a[1]);
                c
            }

            [x, y, z] => {
                let mut a = [*x, *y, *z];
                let c = self.edit_float3(field, label, &mut a, speed);
                (*x, *y, *z) = (a[0], a[1], a[2]);
                c
            }

            _ => false,
        };

        before.iter().zip(v.iter()).map(|(a, b)| changed && a != b).collect()
    }

    /// Colours are linear values that may exceed 1 (HDR); alpha is a fourth component.
    fn edit_color3(&mut self, field: &str, label: &str, v: &mut [f32; 3]) -> bool;
    fn edit_color4(&mut self, field: &str, label: &str, v: &mut [f32; 4]) -> bool;
    fn edit_bool(&mut self, field: &str, label: &str, v: &mut bool) -> bool;
    fn edit_string(&mut self, field: &str, label: &str, v: &mut String) -> bool;
    fn edit_choice(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String]) -> bool;

    /// [`Self::edit_choice`] with a tooltip per choice (the current one's on the row, each one's on its entry in the list).
    fn edit_choice_tips(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String], tips: &[String]) -> bool {
        let _ = tips;
        self.edit_choice(field, label, index, choices)
    }

    /// [`Self::edit_choice`] with a picture left of each entry (and of the current one): `icons[i]` the texture id of entry `i`'s, none
    /// for none. By default the choice without pictures.
    fn edit_choice_icons(&mut self, field: &str, label: &str, index: &mut i32, choices: &[String], icons: &[Option<u64>]) -> bool {
        let _ = icons;
        self.edit_choice(field, label, index, choices)
    }

    /// The texture id of a picture of the game's files (a path in the packs, a PNG), for [`Self::edit_choice_icons`]: none until it is
    /// read (the panel asks for it; it shows a frame later), and none by default.
    fn choice_icon(&mut self, path: &str) -> Option<u64> {
        let _ = path;
        None
    }

    /// A tooltip on the row drawn last.
    fn tooltip(&mut self, text: &str) {
        let _ = text;
    }

    /// Pictures side by side under a label, each (texture id, width, height in points, caption under it). Read only. Nothing by default.
    fn images(&mut self, field: &str, label: &str, images: &[(u64, f32, f32, &str)]) {
        let _ = (field, label, images);
    }

    /// A small chart under a label, full width: each series is its colour (RGBA) and its values from 0 to 1, evenly spaced along x;
    /// `x_end` names the right end of the x axis. Read only. Nothing by default.
    fn plot(&mut self, field: &str, label: &str, series: &[([f32; 4], Vec<f32>)], x_end: &str) {
        let _ = (field, label, series, x_end);
    }
    /// A curve over 0..1 drawn full width under a label, its keys (t, value) handles: drag a key, double-click empty space to add one,
    /// right-click a key to remove it (two stay). Values are drawn between `lo` and `hi`; `colour` is the line's RGBA. True on every frame
    /// the keys changed; `gesture_ended` is true on the frame the drag ends. Nothing by default (false).
    fn edit_curve(&mut self, field: &str, label: &str, keys: &mut Vec<(f32, f32)>, lo: f32, hi: f32, colour: [f32; 4]) -> bool {
        let _ = (field, label, keys, lo, hi, colour);
        false
    }

    /// A colour ramp under a label, full width: each stop is its position in 0..1 and its RGBA (alpha drawn over a checker). Read only.
    /// Nothing by default.
    fn gradient(&mut self, field: &str, label: &str, stops: &[(f32, [f32; 4])]) {
        let _ = (field, label, stops);
    }

    /// A table, full width: each column is (header, its tooltip, its width weight; 0: as wide as its contents). Until [`Self::end_table`],
    /// [`Self::table_row`] starts a row and [`Self::table_cell`] the next cell, which holds one widget (or `row_buttons`) drawn without
    /// its label (the label still names it, and the hint is its tooltip). False when it is not drawn (call no table method then). By
    /// default it is not a table: every cell is a row of its own (true).
    fn begin_table(&mut self, field: &str, columns: &[(&str, &str, f32)]) -> bool {
        let _ = (field, columns);
        true
    }

    /// Starts a row of the table; true when the mouse was over it (on the last frame). False by default.
    fn table_row(&mut self) -> bool {
        false
    }

    /// The next cell of the row.
    fn table_cell(&mut self) {}

    /// Marks the current row (its background).
    fn highlight_row(&mut self) {}

    fn end_table(&mut self) {}

    /// A text that can be clicked to pick it, shown picked when `selected` (a list's entry, a table's first cell). True when clicked. By
    /// default a button.
    fn selectable(&mut self, field: &str, label: &str, selected: bool) -> bool {
        let _ = selected;
        self.button(field, label, true)
    }

    /// A top-down sketch under a label, full width: squares on a plane, x to the right and y up, each with its centre and side in the
    /// sketch's units (a grid line every unit; the view fits them). `highlight` is drawn marked. Returns the square under the mouse.
    /// Read only. Nothing by default.
    fn sketch(&mut self, field: &str, label: &str, squares: &[SketchSquare], highlight: Option<usize>) -> Option<usize> {
        let _ = (field, label, squares, highlight);
        None
    }
    fn gesture_ended(&mut self) -> bool;

    /// A float in `[lo, hi]`: a number box and a slider (TEd's `DoubleBoxSlider`, the widget of every ranged float property).
    fn edit_slider(&mut self, field: &str, label: &str, v: &mut f32, lo: f32, hi: f32) -> bool {
        self.edit_float(field, label, v, (hi - lo) * 0.005, lo, hi)
    }

    /// An int in `[lo, hi]` with a slider (`IntBoxSlider`).
    fn edit_int_slider(&mut self, field: &str, label: &str, v: &mut i64, lo: i64, hi: i64) -> bool {
        let _ = (lo, hi);
        self.edit_int(field, label, v, 0.2)
    }

    /// An angle: the value is in radians, the box shows degrees; the range is `[0, max]` radians.
    fn edit_angle(&mut self, field: &str, label: &str, radians: &mut f32, max: f32) -> bool {
        let mut deg = radians.to_degrees();
        let changed = self.edit_float(field, label, &mut deg, 0.5, 0.0, max.to_degrees());
        if changed {
            *radians = deg.to_radians();
        }

        changed
    }

    /// A row of check boxes (the seasons, the flags): `on[i]` is the state of `names[i]`.
    fn edit_checks(&mut self, field: &str, label: &str, names: &[&str], on: &mut [bool]) -> bool {
        let _ = label;
        let mut changed = false;
        for (i, name) in names.iter().enumerate() {
            changed |= self.edit_bool(&format!("{field}.{name}"), name, &mut on[i]);
        }

        changed
    }
}
