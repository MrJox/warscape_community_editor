//! The curves of a `ranged_property`, as text: `alpha_min,16711680;0.0,0.000212;0.204703,0.801828|alpha_max,65280;...`. Each curve is a
//! head (its name, then the colour the game's editor drew it in) and its keys (t, value). Read and written back losslessly: an edit
//! rewrites only the keys it changed, every other byte (number style, separators, trailing ones) stays.
//!
//! Three Kingdoms' curves say more: a key goes on after its value with how the curve arrives at it and leaves it (and, in half of them,
//! two tangents), and a list of the axes follows the last curve:
//! `x_min,8405056;0.0,0.5,linear,log3;0.3,2.0,sine,linear|x_max,...:x,1;0,1` (docs/formats/weather_files.md, "VFX").

/// The interpolations of Three Kingdoms' keys: the word in the files and the game's name of it (the table in its executable).
pub const INTERPOLATIONS: [(&str, &str); 14] = [
    ("linear", "Linear"),
    ("step", "Step"),
    ("step_next", "Step next"),
    ("exp1", "Exponential (base 1.41)"),
    ("exp3", "Exponential (base 3)"),
    ("log1", "Logarithmic (base 1.41)"),
    ("log3", "Logarithmic (base 3)"),
    ("sine", "Sine (fade in)"),
    ("sine_recip", "Sine (fade out)"),
    ("s", "S-curve"),
    ("s_inv", "S-curve (inverted)"),
    ("bezier_q", "Bezier (quadratic)"),
    ("bezier_c", "Bezier (cubic)"),
    ("spline", "Spline"),
];

/// One key, with the text of its two numbers (None for a key an edit made or moved).
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub t: f32,
    pub v: f32,
    raw: Option<String>,

    /// What follows the value: `,linear,log3` or `,linear,log3,-0.05,0.0,0.05,0.0` (Three Kingdoms), else nothing.
    tail: String,
}

impl Key {
    /// How the curve arrives at the key and how it leaves it, for a key that says so.
    pub fn interpolations(&self) -> Option<(&str, &str)> {
        let mut fields = self.tail.split(',').skip(1);
        Some((fields.next()?, fields.next()?))
    }

    /// The tail of a new key beside this one: as many fields, straight on both sides, the tangents the game gives a key without any.
    fn plain_tail(&self) -> &'static str {
        match self.tail.split(',').count() {
            0..3 => "",
            3..7 => ",linear,linear",
            _ => ",linear,linear,-0.05,0.0,0.05,0.0",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// `alpha_min,16711680`.
    head: String,
    pub keys: Vec<Key>,

    /// The text ended with `;` after the last key.
    trailing_semicolon: bool,

    /// An edit leaves the keys in the file's order (a text with a list of axes); else it writes them in t order.
    keeps_order: bool,
}

impl Curve {
    /// The curve's name (`alpha_min`, `outer_radius_max`).
    pub fn name(&self) -> &str {
        self.head.split(',').next().unwrap_or_default()
    }

    /// The colour the game's editor drew the curve in (`0x00BBGGRR` as the files have it, red in the low byte), as RGBA.
    pub fn colour(&self) -> Option<[f32; 4]> {
        let c = self.head.split(',').nth(1)?.trim().parse::<u32>().ok()?;
        Some([(c & 0xff) as f32 / 255.0, ((c >> 8) & 0xff) as f32 / 255.0, ((c >> 16) & 0xff) as f32 / 255.0, 1.0])
    }

    /// The indices of the keys in t order (files have them in any order).
    fn order(&self) -> Vec<usize> {
        let mut order = (0..self.keys.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| self.keys[a].t.total_cmp(&self.keys[b].t));
        order
    }

    /// The keys in t order (the runtime sorts them).
    pub fn sorted_keys(&self) -> Vec<&Key> {
        self.order().into_iter().map(|k| &self.keys[k]).collect()
    }

    /// The numbers of the keys in t order.
    pub fn points(&self) -> Vec<(f32, f32)> {
        self.sorted_keys().iter().map(|k| (k.t, k.v)).collect()
    }

    /// The keys set to `points` (in t order): a key whose numbers did not change keeps its text, a moved one what follows its numbers.
    /// With `keeps_order` each key keeps its place in the text too; only keys that come to one t may change places with each other.
    pub fn set_points(&mut self, points: &[(f32, f32)]) {
        let order = self.order();
        let old = std::mem::take(&mut self.keys);
        let same = |k: usize, p: &(f32, f32)| old[k].t == p.0 && old[k].v == p.1;

        // The key each point comes from: those that stayed at both ends, then the ones between with the same numbers. When there are as
        // many points as keys, the others are the keys left over, moved.
        let head = order.iter().zip(points).take_while(|&(&k, p)| same(k, p)).count();
        let tail = order[head..].iter().rev().zip(points[head..].iter().rev()).take_while(|&(&k, p)| same(k, p)).count();
        let (between, end) = order[head..].split_at(order.len() - head - tail);
        let mut left = between.to_vec();
        let mut changed = points[head..points.len() - tail]
            .iter()
            .map(|p| left.iter().position(|&k| same(k, p)).map(|at| left.remove(at)))
            .collect::<Vec<_>>();
        if order.len() == points.len() {
            for (from, k) in changed.iter_mut().filter(|from| from.is_none()).zip(left) {
                *from = Some(k);
            }
        }

        let sources = order[..head].iter().copied().map(Some).chain(changed).chain(end.iter().copied().map(Some));

        // Each key with its place in the file: a new one's is right after the key before it.
        let mut keys = Vec::<(usize, Key)>::with_capacity(points.len());
        for (&(t, v), from) in points.iter().zip(sources) {
            let raw = from.filter(|&k| same(k, &(t, v))).and_then(|k| old[k].raw.clone());
            let tail = match from {
                Some(k) => old[k].tail.clone(),
                None => keys.last().map(|(_, k)| k).or(old.first()).map_or("", Key::plain_tail).to_owned(),
            };
            let place = from.or(keys.last().map(|(place, _)| *place)).unwrap_or(0);
            keys.push((place, Key { t, v, raw, tail }));
        }

        if self.keeps_order {
            // Keys at one t are read in the file's order: they share their places out in the edit's order, the other keys stay.
            for run in keys.chunk_by_mut(|a, b| a.1.t == b.1.t) {
                let mut places = run.iter().map(|(place, _)| *place).collect::<Vec<_>>();
                places.sort_unstable();
                run.iter_mut().zip(places).for_each(|((place, _), to)| *place = to);
            }

            keys.sort_by_key(|(place, _)| *place);
        }

        self.keys = keys.into_iter().map(|(_, k)| k).collect();
    }

    /// Sets how the curve arrives at (`side` 0) or leaves (1) a key, by its place in t order. Nothing for a key that does not say.
    pub fn set_interpolation(&mut self, key: usize, side: usize, word: &str) {
        let Some(&k) = self.order().get(key) else { return };
        let mut fields = self.keys[k].tail.split(',').collect::<Vec<_>>();
        if let Some(field) = fields.get_mut(1 + side.min(1)) {
            *field = word;
            self.keys[k].tail = fields.join(",");
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curves {
    pub curves: Vec<Curve>,

    /// The text ended with `|`.
    trailing_bar: bool,

    /// Three Kingdoms' list of the axes after the last curve, from its `:` on (`:x,1;0,1|y,0;2,3`: each axis with a flag and its curves
    /// by their place in the text). It names no keys, so no edit of them changes it.
    axes: String,
}

/// C's `atof`: the longest numeric prefix, 0 for none.
fn atof(s: &str) -> f32 {
    wce_formats::c_num::strtod(s).unwrap_or(0.0) as f32
}

/// Keys as a command gives them, `0.0,1.5;1.0,2`, in t order. Anything but a time and a value is an error: a key in the files' longer form
/// (`0.0,0.5,linear,log3`) would lose what it says of the curve's way.
pub fn parse_points(text: &str) -> Result<Vec<(f32, f32)>, String> {
    let number = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    let mut points = Vec::new();
    for key in text.split(';').filter(|k| !k.trim().is_empty()) {
        let point = key.split_once(',').and_then(|(t, v)| Some((number(t)?, number(v)?)));
        points.push(point.ok_or_else(|| format!("'{key}' is not a time and a value (interpolations: vfx_interpolation)"))?);
    }

    if points.is_empty() {
        return Err("no keys given".to_owned());
    }

    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(points)
}

/// A number as the files write them: up to six decimals, at least one.
pub fn format_number(v: f32) -> String {
    let mut s = format!("{v:.6}");
    while s.ends_with('0') && !s.ends_with(".0") {
        s.pop();
    }

    if s == "-0.0" { "0.0".to_owned() } else { s }
}

impl Curves {
    pub fn parse(text: &str) -> Self {
        let (text, axes) = text.split_at(text.find(':').unwrap_or(text.len()));
        let mut out = Curves { trailing_bar: text.ends_with('|'), axes: axes.to_owned(), ..Default::default() };
        let body = text.strip_suffix('|').unwrap_or(text);
        if body.is_empty() {
            return out;
        }

        for piece in body.split('|') {
            let trailing_semicolon = piece.ends_with(';');
            let piece = piece.strip_suffix(';').unwrap_or(piece);
            let mut parts = piece.split(';');
            let head = parts.next().unwrap_or_default().to_owned();
            let keys = parts
                .filter_map(|key| {
                    let (t, rest) = key.split_once(',')?;
                    let v = rest.split(',').next().unwrap_or_default();
                    let (numbers, tail) = key.split_at(t.len() + 1 + v.len());
                    Some(Key { t: atof(t), v: atof(v), raw: Some(numbers.to_owned()), tail: tail.to_owned() })
                })
                .collect();
            out.curves.push(Curve { head, keys, trailing_semicolon, keeps_order: !axes.is_empty() });
        }

        out
    }

    pub fn find(&self, name: &str) -> Option<&Curve> {
        self.curves.iter().find(|c| c.name() == name)
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut Curve> {
        self.curves.iter_mut().find(|c| c.name() == name)
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        for (i, c) in self.curves.iter().enumerate() {
            if i > 0 {
                out.push('|');
            }

            out += &c.head;
            for k in &c.keys {
                out.push(';');
                match &k.raw {
                    Some(raw) => out += raw,
                    None => out += &format!("{},{}", format_number(k.t), format_number(k.v)),
                }

                out += &k.tail;
            }

            if c.trailing_semicolon {
                out.push(';');
            }
        }

        if self.trailing_bar {
            out.push('|');
        }

        out + &self.axes
    }
}

/// `n` values of keys joined linearly over 0..1 (flat outside them), clamped to 0..1: a read-only plot.
pub fn sample(keys: &[(f32, f32)], n: usize) -> Vec<f32> {
    let eval = |t: f32| {
        let Some(first) = keys.first() else { return 0.0 };
        if t <= first.0 {
            return first.1;
        }

        for pair in keys.windows(2) {
            let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
            if t <= t1 {
                let a = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
                return v0 + (v1 - v0) * a;
            }
        }

        keys.last().map_or(0.0, |k| k.1)
    };

    (0..n).map(|i| eval(i as f32 / (n.max(2) - 1) as f32).clamp(0.0, 1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "alpha_min,16711680;0.0,0.000212;0.204703,0.801828|alpha_max,65280;0.0,1;1.0,0.50;|";

    #[test]
    fn reads_and_writes_back_unchanged() {
        let c = Curves::parse(TEXT);
        assert_eq!(c.curves.len(), 2);
        assert_eq!(c.curves[0].name(), "alpha_min");
        assert_eq!(c.curves[0].points(), vec![(0.0, 0.000212), (0.204703, 0.801828)]);
        assert_eq!(c.curves[0].colour(), Some([0.0, 0.0, 1.0, 1.0]));
        assert_eq!(c.write(), TEXT);
        assert_eq!(Curves::parse("").write(), "");
    }

    #[test]
    fn an_edit_rewrites_only_the_keys_it_changed() {
        let mut c = Curves::parse(TEXT);
        c.find_mut("alpha_max").unwrap().set_points(&[(0.0, 1.0), (0.5, 0.25), (1.0, 0.5)]);
        assert_eq!(c.write(), "alpha_min,16711680;0.0,0.000212;0.204703,0.801828|alpha_max,65280;0.0,1;0.5,0.25;1.0,0.50;|");
    }

    #[test]
    fn keys_out_of_order_are_read_in_order_and_kept_until_edited() {
        let text = "emission_min,255;1.0,0;0.0,0;0.5,12.0";
        let mut c = Curves::parse(text);
        assert_eq!(c.curves[0].points(), vec![(0.0, 0.0), (0.5, 12.0), (1.0, 0.0)]);
        assert_eq!(c.write(), text);
        let mut pts = c.curves[0].points();
        pts[1].1 = 10.0;
        c.curves[0].set_points(&pts);
        assert_eq!(c.write(), "emission_min,255;0.0,0;0.5,10.0;1.0,0");
    }

    /// Three Kingdoms' form, its keys out of order as most of its files have them.
    const TK_TEXT: &str =
        "x_min,8405056;0.3,2.0,sine,linear;0.0,0.5,linear,log3|x_max,16728128;1.0,4.5,linear,linear;0.0,1.0,linear,step:x,1;0,1";

    #[test]
    fn three_kingdoms_axes_are_no_curves() {
        let c = Curves::parse(TK_TEXT);
        assert_eq!(c.curves.iter().map(Curve::name).collect::<Vec<_>>(), ["x_min", "x_max"]);
        assert_eq!(c.curves[1].points(), vec![(0.0, 1.0), (1.0, 4.5)]);
        assert_eq!(c.curves[0].sorted_keys()[0].interpolations(), Some(("linear", "log3")));
        assert_eq!(c.write(), TK_TEXT);

        let xyz = "x_min,1;0.0,0.0,linear,linear|y_min,2;0.0,1.0,linear,linear|z_min,3;0.0,2.0,linear,linear:x,0;0,1|y,0;2,3|z,0;4,5";
        assert_eq!(Curves::parse(xyz).curves.len(), 3);
        assert_eq!(Curves::parse(xyz).write(), xyz);
        assert_eq!(Curves::parse(TEXT).curves[0].sorted_keys()[0].interpolations(), None);
    }

    #[test]
    fn a_moved_key_keeps_what_follows_its_numbers() {
        let mut c = Curves::parse(TK_TEXT);
        c.find_mut("x_max").unwrap().set_points(&[(0.0, 1.0), (1.0, 3.25)]);
        assert_eq!(c.write(), TK_TEXT.replace("1.0,4.5,", "1.0,3.25,"));

        c.find_mut("x_min").unwrap().set_points(&[(0.0, 0.5), (0.4, 2.5)]);
        assert_eq!(c.write(), TK_TEXT.replace("1.0,4.5,", "1.0,3.25,").replace("0.3,2.0,", "0.4,2.5,"));

        let tangents = "x_min,1;0.0,0.5,linear,log3,-0.05,0.0,0.05,0.0;1.0,0.5,sine,linear,-0.2,0.9,0.05,0.0:x,0;0,0";
        let mut c = Curves::parse(tangents);
        c.curves[0].set_points(&[(0.0, 0.5), (1.0, 0.75)]);
        assert_eq!(c.write(), tangents.replace("1.0,0.5,sine", "1.0,0.75,sine"));
    }

    #[test]
    fn a_key_moved_past_another_keeps_what_follows_its_numbers() {
        let mut c = Curves::parse("x_min,1;0.0,1.0,linear,exp1;0.5,2.0,sine,log3;1.0,3.0,s,linear:x,0;0,0");
        c.curves[0].set_points(&[(0.0, 1.0), (1.0, 3.0), (1.5, 2.0)]);
        assert_eq!(c.write(), "x_min,1;0.0,1.0,linear,exp1;1.5,2.0,sine,log3;1.0,3.0,s,linear:x,0;0,0");
    }

    #[test]
    fn a_new_key_has_the_fields_of_its_neighbours() {
        let mut c = Curves::parse(TK_TEXT);
        c.find_mut("x_max").unwrap().set_points(&[(0.0, 1.0), (0.5, 2.0), (1.0, 4.5)]);
        assert_eq!(c.write(), TK_TEXT.replace("0.0,1.0,linear,step", "0.0,1.0,linear,step;0.5,2.0,linear,linear"));

        // Removed again: the text as it was.
        c.find_mut("x_max").unwrap().set_points(&[(0.0, 1.0), (1.0, 4.5)]);
        assert_eq!(c.write(), TK_TEXT);

        let mut c = Curves::parse("x_min,1;0.5,0.5,linear,log3,-0.05,0.0,0.05,0.0:x,0;0,0");
        c.curves[0].set_points(&[(0.25, 1.0), (0.5, 0.5)]);
        assert_eq!(c.write(), "x_min,1;0.25,1.0,linear,linear,-0.05,0.0,0.05,0.0;0.5,0.5,linear,log3,-0.05,0.0,0.05,0.0:x,0;0,0");
    }

    #[test]
    fn a_key_moved_onto_another_reads_in_the_edits_order() {
        // The later key comes first in the file: at one t it would be read before the other.
        let mut c = Curves::parse("x_min,1;0.5,2.0,sine,linear;0.0,1.0,linear,linear:x,0;0,0");
        let points = [(0.5, 1.0), (0.5, 2.0)];
        c.curves[0].set_points(&points);
        assert_eq!(c.curves[0].points(), points);
        assert_eq!(c.write(), "x_min,1;0.5,1.0,linear,linear;0.5,2.0,sine,linear:x,0;0,0");
    }

    #[test]
    fn a_key_dragged_against_another_leaves_the_rest_in_place() {
        let text = "x_min,1;0.75,3.0,s,linear;0.5,2.0,sine,linear;1.0,4.0,linear,step;0.0,1.0,linear,linear:x,0;0,0";
        let mut c = Curves::parse(text);
        let points = [(0.0, 1.0), (0.75, 2.0), (0.75, 3.0), (1.0, 4.0)];
        c.curves[0].set_points(&points);
        assert_eq!(c.curves[0].points(), points);
        assert_eq!(c.write(), "x_min,1;0.75,2.0,sine,linear;0.75,3.0,s,linear;1.0,4.0,linear,step;0.0,1.0,linear,linear:x,0;0,0");
    }

    #[test]
    fn a_commands_keys_are_times_and_values_or_an_error() {
        assert_eq!(parse_points("1, 2.5;0.0,1;"), Ok(vec![(0.0, 1.0), (1.0, 2.5)]));
        for text in ["", ";", "0.0", "0.0,x", "0.0,NaN", "0.0,1.0;0.5,2.0,sine,linear"] {
            assert!(parse_points(text).is_err(), "{text}");
        }
    }

    #[test]
    fn interpolations_are_set_by_the_keys_place_in_t_order() {
        let mut c = Curves::parse(TK_TEXT);
        let min = c.find_mut("x_min").unwrap();
        min.set_interpolation(1, 0, "s_inv");
        min.set_interpolation(0, 1, "linear");
        assert_eq!(c.write(), TK_TEXT.replace("2.0,sine,linear", "2.0,s_inv,linear").replace("0.5,linear,log3", "0.5,linear,linear"));

        // Attila's keys have none.
        let mut c = Curves::parse(TEXT);
        c.curves[0].set_interpolation(0, 0, "sine");
        assert_eq!(c.write(), TEXT);
    }

    #[test]
    fn numbers_are_written_as_the_files_write_them() {
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(2.0), "2.0");
        assert_eq!(format_number(-0.0), "0.0");
        assert_eq!(format_number(0.1234567), "0.123457");
    }
}
