//! What the Tile tool is about to place (the Create panel's entry): a type with its key, the values the Inspector changed and a turn. Its text
//! is what the preview shows and what a click inserts, so the two are always the same thing.

use std::collections::BTreeMap;

use wce_editor_core::inspector::Inspector;
use wce_foundation::math::{Double3, Double3x3};
use wce_tile::properties::{Access, Kind, RuleContext, access, schema};
use wce_tile::ted_scene::TedScene;
use wce_tile::world_transform::{rotate_world_yaw, set_world_position, set_world_rotation, world_transform};

use super::edits::{edit_value, point_instance, scene_point};
use super::{BoundaryKind, TileDocument, item_of};

/// A thing to place: an instance of `kind` (`key`: its building, tree, decal, model or effect), these attributes over the type's defaults
/// (raw values), turned `yaw` degrees about the vertical.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub kind: String,
    pub key: String,
    pub attrs: BTreeMap<String, String>,
    pub yaw: f32,

    /// A building's height over (under: negative) what it is placed on, metres.
    pub rise: f32,
}

pub(crate) const RISE_TIP: &str = "How far over the ground it stands, in metres; under 0 it is sunk into it (a rock). It follows the ground at \
     that height when the ground is sculpted or it is moved.";

impl Draft {
    pub fn new(kind: &str, key: &str) -> Self {
        Self { kind: kind.to_owned(), key: key.to_owned(), ..Default::default() }
    }
}

/// A boundary preset by its label (`BoundaryKind::label`).
fn boundary_kind(label: &str) -> Option<BoundaryKind> {
    BoundaryKind::ALL.into_iter().find(|k| k.label() == label)
}

/// The facing of a capture location draft's flag in degrees (`flag_facing`, radians; 0 without one): a semicircle's or square's turn
/// when none is given.
fn draft_flag_degrees(attrs: &BTreeMap<String, String>) -> f64 {
    attrs.get("flag_facing").and_then(|v| v.trim().parse::<f64>().ok()).map_or(0.0, f64::to_degrees)
}

/// `text` (an element) turned `yaw` degrees about the vertical through its position.
pub fn turned(text: &[u8], yaw: f32) -> Vec<u8> {
    if yaw.rem_euclid(360.0) == 0.0 {
        return text.to_vec();
    }

    let Ok(mut sc) = TedScene::parse_any(text.to_vec()) else { return text.to_vec() };
    let els = sc.doc().elements();
    let Some(root) = (0..els.len()).find(|&e| els[e].parent.is_none()) else { return text.to_vec() };
    rotate_world_yaw(&mut sc, root, f64::from(yaw).to_radians());
    sc.save()
}

/// An element's text with its root turned to `rotation` in the world (it stands at the origin of a layer that is not turned).
pub fn rotated(text: &[u8], rotation: &Double3x3) -> Vec<u8> {
    let Ok(mut sc) = TedScene::parse_any(text.to_vec()) else { return text.to_vec() };
    let els = sc.doc().elements();
    let Some(root) = (0..els.len()).find(|&e| els[e].parent.is_none()) else { return text.to_vec() };
    wce_tile::world_transform::set_world_rotation(&mut sc, root, rotation);
    sc.save()
}

/// The rotation that takes the up axis (+y) to `normal` (the shortest one: about the axis up x normal).
pub fn tilt_to(normal: Double3) -> Double3x3 {
    let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
    if len < 1e-12 {
        return Double3x3::IDENTITY;
    }

    let n = normal * (1.0 / len);

    // up x n = (n.z, 0, -n.x); its length is the sine, n.y the cosine.
    let (ax, az) = (n.z, -n.x);
    let s = (ax * ax + az * az).sqrt();
    if s < 1e-12 {
        return if n.y > 0.0 { Double3x3::IDENTITY } else { Double3x3::rotation_x(std::f64::consts::PI) };
    }

    let (kx, kz, c) = (ax / s, az / s, n.y);
    let t = 1.0 - c;

    // Rodrigues about (kx, 0, kz).
    Double3x3 { m: [[t * kx * kx + c, -s * kz, t * kx * kz], [s * kz, c, -s * kx], [t * kx * kz, s * kx, t * kz * kz + c]] }
}

/// `text` (an element) tilted so that its up axis is `normal` (its turn about it kept).
pub fn tilted(text: &[u8], normal: Double3) -> Vec<u8> {
    let Ok(mut sc) = TedScene::parse_any(text.to_vec()) else { return text.to_vec() };
    let els = sc.doc().elements();
    let Some(root) = (0..els.len()).find(|&e| els[e].parent.is_none()) else { return text.to_vec() };
    let world = world_transform(&sc, root).rotation;
    set_world_rotation(&mut sc, root, &(tilt_to(normal) * world));
    sc.save()
}

/// `text` (an element) with an attribute of its start tag set (replacing the one it has).
pub fn with_root_attr(text: &[u8], name: &str, value: &str) -> Vec<u8> {
    let Some(end) = text.iter().position(|&c| c == b'>') else { return text.to_vec() };
    let end = if end > 0 && text[end - 1] == b'/' { end - 1 } else { end };
    let tag = String::from_utf8_lossy(&text[..end]).into_owned();
    let tag = match tag.find(&format!(" {name}=\"")) {
        Some(at) => {
            let close = tag[at + name.len() + 3..].find('"').map_or(tag.len(), |i| at + name.len() + 3 + i + 1);
            format!("{}{}", &tag[..at], &tag[close..])
        }

        None => tag,
    };

    let mut out = format!("{tag} {name}=\"{value}\"").into_bytes();
    out.extend_from_slice(&text[end..]);
    out
}

impl TileDocument {
    /// The text of a placed draft, at the origin (a click puts it where it goes).
    pub fn draft_text(&self, d: &Draft) -> Option<Vec<u8>> {
        let mut n = if d.kind == "BUILDING_INSTANCE" {
            if d.key.is_empty() {
                return None;
            }

            let n = wce_tile::new_instances::NewInstance::new(&d.kind).attr("key", d.key.as_str()).attr("name", d.key.as_str());
            if self.tile().is_rome2() { n.attr("burn_amount", wce_tile::new_instances::ROME2_BURN_AMOUNT) } else { n }
        } else {
            point_instance(&d.kind, wce_foundation::math::Double3::ZERO, &d.key, self.tile().unit()).ok()?
        };

        n.attrs.extend(d.attrs.clone());

        // A capture location's boundary preset (the draft's, not the element's attributes).
        let preset = super::edits::DRAFT_BOUNDARY.map(|k| n.attrs.remove(k));
        if d.kind == "CaptureLocationInstance"
            && let Some(kind) = preset[0].as_deref().and_then(boundary_kind)
        {
            let u = self.tile().unit();
            let size = preset[1].as_deref().and_then(|v| v.parse::<f64>().ok()).unwrap_or(20.0).max(0.5);
            let turn = preset[2].as_deref().and_then(|v| v.parse::<f64>().ok()).unwrap_or_else(|| draft_flag_degrees(&n.attrs));
            n.children = vec![wce_tile::new_instances::element_text(&super::edits::preset_boundary(kind, size * u, turn)).ok()?];
        }

        let text = wce_tile::new_instances::element_text(&n).ok()?;
        Some(turned(&text, d.yaw))
    }

    /// A capture location draft's Inspector rows of its boundary (`DRAFT_BOUNDARY`): its preset shape, size and turn. Returns whether
    /// they changed.
    fn inspect_draft_boundary(d: &mut Draft, ins: &mut dyn Inspector) -> bool {
        let [shape_key, size_key, turn_key] = super::edits::DRAFT_BOUNDARY;
        ins.section("Boundary");
        let kinds = [BoundaryKind::Circle, BoundaryKind::Semicircle, BoundaryKind::Square];
        let names = kinds.map(|k| k.label().to_owned());
        let now = d.attrs.get(shape_key).and_then(|v| boundary_kind(v)).unwrap_or(BoundaryKind::Circle);
        let mut idx = kinds.iter().position(|&k| k == now).unwrap_or(0) as i32;
        let mut changed = false;
        ins.hint("The shape of the boundary the new capture location gets.");
        if ins.edit_choice(shape_key, "shape", &mut idx, &names) {
            d.attrs.insert(shape_key.to_owned(), kinds[idx.clamp(0, 2) as usize].label().to_owned());
            changed = true;
        }

        let mut size = d.attrs.get(size_key).and_then(|v| v.parse::<f32>().ok()).unwrap_or(20.0);
        ins.hint("The boundary's size in metres: a circle's radius, half a square's side.");
        if ins.edit_float(size_key, "size (m: radius or half side)", &mut size, 0.1, 0.5, 500.0) {
            d.attrs.insert(size_key.to_owned(), size.max(0.5).to_string());
            d.attrs.entry(shape_key.to_owned()).or_insert_with(|| now.label().to_owned());
            changed = true;
        }

        let kind = d.attrs.get(shape_key).and_then(|v| boundary_kind(v)).unwrap_or(now);
        if kind.turns() {
            let mut turn = d.attrs.get(turn_key).and_then(|v| v.parse::<f32>().ok()).unwrap_or_else(|| draft_flag_degrees(&d.attrs) as f32);
            ins.hint("Which way the boundary faces, in degrees (0: +z); left alone, the way the flag faces.");
            if ins.edit_float(turn_key, "turn (deg; 0: +z; default: the flag's facing)", &mut turn, 1.0, -360.0, 360.0) {
                d.attrs.insert(turn_key.to_owned(), turn.to_string());
                changed = true;
            }
        }

        changed
    }

    /// The Inspector of a draft: the type's properties (TEd's Property Editor rows) with the draft's values, else the kit's defaults; an edit
    /// changes the draft (`turnable`: a placed type, with its turn). Not shown: what a click decides (position, flags) and the key (the Create panel's entry). Returns whether it changed.
    /// The value a new one of the draft's kind gets for `attr` without the draft's own: its kind's own (an effect's scale) over the
    /// type's defaults.
    fn draft_default(&self, kind: &str, key: &str, attr: &str) -> Option<String> {
        let own = point_instance(kind, Double3::ZERO, key, self.tile().unit()).map(|n| n.attrs).unwrap_or_default();
        own.get(attr).cloned().or_else(|| {
            let template = wce_tile::new_instances::template(kind)?;
            template.attrs.iter().find(|(k, _)| *k == attr).map(|(_, v)| (*v).to_owned())
        })
    }

    /// The draft's scale (its own, else what a new one gets) as three axes, when its kind has an editable scale.
    pub fn draft_scale(&self, d: &Draft) -> Option<[f32; 3]> {
        let prop = schema(&d.kind)?.iter().find(|p| p.attr == "scale")?;
        let text = d.attrs.get("scale").cloned().or_else(|| self.draft_default(&d.kind, &d.key, "scale")).unwrap_or_else(|| "1".to_owned());
        match prop.kind {
            Kind::Vec3 => wce_tile::properties::parse_vec3_text(&text),
            _ => text.trim().parse::<f32>().ok().map(|s| [s; 3]),
        }
    }

    /// Sets the draft's scale (`draft_scale`'s axes; a single number takes the first, within its range).
    pub fn set_draft_scale(&self, d: &mut Draft, v: [f32; 3]) {
        let Some(prop) = schema(&d.kind).and_then(|s| s.iter().find(|p| p.attr == "scale")) else { return };
        let text = match prop.kind {
            Kind::Vec3 => wce_tile::properties::format_vec3(v),
            Kind::Slider(lo, hi) => wce_tile::properties::format_float(v[0].clamp(lo, hi)),
            _ => wce_tile::properties::format_float(v[0]),
        };
        d.attrs.insert("scale".to_owned(), text);
    }

    pub fn inspect_draft(&self, d: &mut Draft, turnable: bool, ins: &mut dyn Inspector) -> bool {
        ins.section(&format!("New {}", d.kind));
        if !d.key.is_empty() {
            ins.text("key", if d.kind == "VFXInstance" { "vfx" } else { "key" }, &d.key);
        }

        let Some(props) = schema(&d.kind) else { return false };
        // The values a new one gets without the draft's: its kind's own (an effect's scale) over the type's defaults.
        let (kind, key) = (d.kind.clone(), d.key.clone());
        let default = |attr: &str| self.draft_default(&kind, &key, attr);
        let before = d.yaw;
        let mut yaw = d.yaw;
        if turnable {
            ins.hint("The turn the new item is placed with, in degrees; R and Shift+R turn it too.");
        }

        if turnable && ins.edit_float("yaw", "turn (deg; R / Shift+R)", &mut yaw, 1.0, -360.0, 360.0) {
            d.yaw = yaw;
        }

        let rise = d.rise;
        if turnable && d.kind == "BUILDING_INSTANCE" {
            ins.hint(RISE_TIP);
            ins.edit_float("rise", "height (m; Shift+mouse)", &mut d.rise, 0.02, -100.0, 100.0);
        }

        let category = if d.kind == "BUILDING_INSTANCE" { self.tile().building_category(&d.key) } else { None };
        ins.section("Properties");
        let mut changed = d.yaw != before || d.rise != rise;
        for prop in props {
            if matches!(prop.attr, "key" | "vfx" | "name")
                || matches!(prop.kind, Kind::Flags | Kind::Position | Kind::Orientation | Kind::DestructionLevel)
            {
                continue;
            }

            let cur = d.attrs.get(prop.attr).cloned().or_else(|| default(prop.attr));
            let present = cur.is_some();
            let cur = cur.unwrap_or_default();

            // TEd's rules, as for a placed one (a building's category decides its wall properties; a draft has no file to go by).
            let ctx = RuleContext {
                category: category.as_deref(),
                shape: d.attrs.get("polygon_shape").map(String::as_str),
                present: false,
                capture_location: wce_tile::export_as_prop::capture_location_set(d.attrs.get("capture_location").map(String::as_str)),
                export_as_prop: wce_tile::export_as_prop::exports_as_prop(
                    d.attrs.get(wce_tile::export_as_prop::EXPORT_AS_PROP_ATTR).map(String::as_str),
                    d.attrs.get("capture_location").map(String::as_str),
                ),
                building_scale: self.tile().building_scale,
            };
            match access(prop, &ctx) {
                Access::Hidden => continue,
                Access::ReadOnly => {
                    ins.text(prop.attr, prop.attr, &cur);
                    continue;
                }

                Access::Edit => {}
            }

            let new = match prop.kind {
                // While placing, the placement chips decide it.
                Kind::Placement if turnable => continue,
                Kind::Placement => {
                    let modes = ["Landscape: Above", "Freeform"].map(str::to_owned);
                    let mut idx = i32::from(cur == "MSM_FREEFORM");
                    let tips = [super::edits::SURFACE_TIPS[0], super::edits::SURFACE_TIPS[1]].map(str::to_owned);
                    ins.edit_choice_tips("surface_mode", "surface_mode", &mut idx, &modes, &tips)
                        .then(|| if idx == 1 { "MSM_FREEFORM" } else { "MSM_LANDSCAPE" }.to_owned())
                }

                Kind::Text => {
                    let mut v = cur.clone();
                    ins.edit_string(prop.attr, prop.attr, &mut v).then_some(v)
                }

                _ => edit_value(&self.tile().game_choices(prop), &cur, present, 1, ins),
            };

            if let Some(v) = new.filter(|v| *v != cur) {
                d.attrs.insert(prop.attr.to_owned(), v);
                changed = true;
            }
        }

        if d.kind == "CaptureLocationInstance" {
            changed |= Self::inspect_draft_boundary(d, ins);
        }

        changed
    }

    /// What an element keeps as points of its own besides its position goes along when it moved from `before` (its local position then):
    /// a civilian shelter's target (in the same frame as the position). Inside an edit.
    pub(crate) fn carry_points(&mut self, g: usize, before: Option<Double3>) {
        let sc = self.tile().tscene();
        if sc.type_of(g) == "CivilianShelter"
            && let (Some(before), Some(after)) = (before, sc.position(g))
            && let Some(target) = sc.get(g, "target").and_then(|v| wce_tile::ted_scene::parse_vec3(&v, "vector"))
        {
            let v = target + (after - before);
            let text = format!(
                "vector({},{},{})",
                wce_tile::ted_scene::format_number(v.x),
                wce_tile::ted_scene::format_number(v.y),
                wce_tile::ted_scene::format_number(v.z)
            );
            self.tscene_mut().set_attr(g, "target", &text);
        }
    }

    /// Inserts an element's text (a draft's, a prefab's group) into `into` and puts it at `at` (world metres; on the terrain under it when
    /// `on_terrain`); `name` renames it. One undo entry named `what`; the selection afterwards is it.
    ///
    /// # Errors
    ///
    /// The text is not an element, or there is no such layer.
    pub fn place_text(
        &mut self,
        what: &str,
        text: &[u8],
        into: usize,
        at: wce_foundation::math::Float3,
        name: Option<&str>,
        on_terrain: bool,
    ) -> Result<usize, String> {
        self.check_structure(&[], Some(into))?;
        self.check_fits([super::edits::text_kind(text)], into)?;
        let mark = self.begin()?;
        let result = (|| -> Result<usize, String> {
            let g = self.tscene_mut().insert_element_text(into, text)?;
            if let Some(name) = name {
                self.tscene_mut().set_attr(g, "name", name);
            }

            // What is placed can be moved with the mouse (a prefab's group, a kit's default, saved without draggable).
            if self.tile().tscene().get(g, "flags").is_some() {
                self.tscene_mut().set_flag(g, "OIF_DRAGGABLE", true);
            }

            let t = self.tile();
            let y = if on_terrain { t.landscape_y(g, at.x, at.z) } else { at.y };
            let p = scene_point(wce_foundation::math::Float3::new(at.x, y, at.z), t.unit());
            let before = self.tile().tscene().position(g);
            set_world_position(self.tscene_mut(), g, p);
            self.carry_points(g, before);

            // What is inside on the landscape goes onto the terrain where it now is: it kept the height it had where it was saved (a
            // prefab's parts floated or sank by the ground's difference).
            let unit = self.tile().unit();
            let inside =
                self.tile().instances_below(&[g]).into_iter().filter(|&e| e != g && self.tile().on_the_terrain(e)).collect::<Vec<_>>();
            for e in inside {
                let t = self.tile();
                let w = wce_tile::world_transform::world_transform(t.tscene(), e).position;
                let (x, z) = ((w.x / unit) as f32, (w.z / unit) as f32);
                let local = t.local_for_world_y(e, f64::from(t.landscape_y(e, x, z)));
                self.tscene_mut().set_position(e, local);
            }

            Ok(g)
        })();

        match result {
            Ok(g) => {
                self.push_splice_added(what.to_owned(), mark, vec![], vec![item_of(g)], &[g]);
                self.tile_mut().pop_in.placed = Some(super::pop_in::Placed::New);
                Ok(g)
            }

            Err(e) => self.rolled_back(mark, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tilt_takes_up_to_the_normal() {
        for n in [
            Double3::new(0.3, 1.0, -0.2),
            Double3::new(-1.0, 0.1, 0.0),
            Double3::new(0.0, 1.0, 0.0),
            Double3::new(0.0, -1.0, 0.0),
            Double3::new(0.2, -0.5, 0.7),
        ] {
            let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
            let up = tilt_to(n) * Double3::new(0.0, 1.0, 0.0);
            assert!((up - n * (1.0 / len)).max_abs_diff(Double3::ZERO) < 1e-12, "{n:?} -> {up:?}");
        }

        let t = with_root_attr(b"<A x=\"1\" wce_surface=\"old\"/>", "wce_surface", "entity");
        assert_eq!(t, b"<A x=\"1\" wce_surface=\"entity\"/>");
    }
}
