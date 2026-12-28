//! The eyedropper (docs/tools/tile/placement.md): hold its key (`tile.eyedropper`, I) and click, or right click > Pick this. On an element,
//! what it is becomes what is placed or drawn next, with its values (a placed prefab's part: the prefab); in a brush mode, the ground under
//! the cursor becomes the brush's: the strongest texture (Paint), the ground type (Ground types), the height (the sculpt brushes: Flatten's
//! height).

use wce_editor::editor::Editor;
use wce_editor::tool::{ViewportEvent, ViewportEventKind};
use wce_editor::{gui, shortcuts};
use wce_foundation::math::Float3;
use wce_scene::render_scene::DocumentId;
use wce_tile::blend_field::three_kingdoms_texture;
use wce_tile::ground_types::GROUND_TYPES;
use wce_tile_editor::tile_document::{Draft, GROUND_ERASE, TileDocument};

use crate::create_panel::{Entry, Make};
use crate::tool::{TileMode, TileTool, document};

/// The eyedropper's action (Settings > Shortcuts), held while clicking.
pub(crate) const EYEDROPPER: &str = "tile.eyedropper";

/// The attributes a pick does not take: where the element is, what it is called, what it is linked to, what its shape works out.
const NOT_TAKEN: [&str; 10] =
    ["flags", "position", "orientation", "key", "vfx", "name", "capture_location", "area", "polygon_shape", "radius"];

impl TileTool {
    /// Whether the eyedropper's key is held (not while typing).
    pub(crate) fn eyedropper_held(&self) -> bool {
        !gui::io().WantTextInput && shortcuts::down(EYEDROPPER)
    }

    /// A viewport event while the eyedropper's key is held: the press picks (what is under the cursor read as a click reads it); the drag
    /// and release are its own (no dab, no box select, no point placed).
    pub(crate) fn eyedropper_input(&mut self, e: &mut Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> bool {
        match ev.kind {
            ViewportEventKind::Press => {
                let mut ev = *ev;
                ev.hit = wce_editor::viewport::pick(e, ev.x, ev.y);
                if let Some(ent) = e.scene.find(ev.hit) {
                    ev.hit_source = ent.source;
                }

                self.status = self.eyedrop(e, &ev, id, ray);
                true
            }

            ViewportEventKind::Drag | ViewportEventKind::Release => true,
            _ => false,
        }
    }

    /// What a click picks: the ground in a brush mode, else the element under the cursor. The status line's text.
    fn eyedrop(&mut self, e: &mut Editor, ev: &ViewportEvent, id: DocumentId, ray: Option<(Float3, Float3)>) -> String {
        if self.drawing {
            return "Eyedropper: finish or cancel the drawing first (Esc)".to_owned();
        }

        if self.mode != TileMode::Select {
            if !self.terrain_hit {
                return "Eyedropper: no ground under the cursor".to_owned();
            }

            return self.pick_ground(e, self.cursor.x, self.cursor.z);
        }

        match self.element_under(e, ev, id, ray) {
            Some(el) => self.pick_element(e, el),
            None => "Eyedropper: nothing to pick there (with a brush on, it reads the ground)".to_owned(),
        }
    }

    /// The ground at a point (metres) as the brush's: the strongest texture, the ground type, or the height.
    pub(crate) fn pick_ground(&mut self, e: &mut Editor, x: f32, z: f32) -> String {
        let Some(d) = document(e) else { return String::new() };
        let t = d.tile_mut();
        match self.mode {
            TileMode::Paint | TileMode::SmoothTextures => {
                if let Err(why) = t.load_blend() {
                    return format!("Eyedropper: {why}");
                }

                let Some(px) = t.blend_pixel_at(x, z) else { return "Eyedropper: no blend map there".to_owned() };
                let (channel, weight) = px.iter().enumerate().max_by_key(|(_, w)| **w).map_or((0, 0), |(c, w)| (c, *w));
                let eight = t.three_kingdoms_textures();
                self.paint_channel = channel as u8;
                if self.mode == TileMode::SmoothTextures {
                    self.set_mode(TileMode::Paint);
                }

                let there = f32::from(weight) * 100.0 / 65535.0;
                match eight.zip(three_kingdoms_texture(channel)) {
                    Some((names, texture)) => format!("Eyedropper: texture {} ({there:.0} % there)", names[texture]),
                    None => format!("Eyedropper: texture group {}, variation {} ({there:.0} % there)", channel / 4 + 1, channel % 4 + 1),
                }
            }

            TileMode::Ground => {
                if let Err(why) = t.load_ground() {
                    return format!("Eyedropper: {why}");
                }

                let Some(rgb) = t.ground_rgb_at(x, z) else { return "Eyedropper: no ground type map there".to_owned() };
                match GROUND_TYPES.iter().position(|(_, c)| *c == rgb) {
                    Some(i) => {
                        self.ground_type = i as u8;
                        format!("Eyedropper: ground type {}", GROUND_TYPES[i].0)
                    }

                    None => {
                        self.ground_type = GROUND_ERASE;
                        "Eyedropper: no ground type there (the brush erases)".to_owned()
                    }
                }
            }

            _ => {
                let h = t.terrain_height(x, z);
                self.brushes.brush.flatten_height = h;
                if self.mode != TileMode::Flatten {
                    self.set_mode(TileMode::Flatten);
                }

                format!("Eyedropper: Flatten to {:.2} m", h * t.unit() as f32)
            }
        }
    }

    /// An element as what is made next: a placed prefab's part arms the prefab; an element its type, its key and its values (the type's
    /// sticky draft takes them), placed or drawn as the Create panel's entry of it is.
    pub(crate) fn pick_element(&mut self, e: &mut Editor, el: usize) -> String {
        let Some(d) = document(e) else { return String::new() };
        let picked = picked(d, el);
        let (en, draft) = match picked {
            Picked::Prefab(key) => {
                let id = format!("prefab|{key}");
                let en = self.create_entry(e, &id).unwrap_or_else(|| Entry::picked(&key, Make::Prefab { key: key.clone() }));
                (en, None)
            }

            Picked::Holder(why) => return format!("Eyedropper: {why}"),
            Picked::Item(draft) => {
                let (kind, key) = (draft.kind.clone(), draft.key.clone());
                let en = self
                    .create_entry(e, &format!("{kind}|{key}"))
                    .or_else(|| self.create_entry(e, &format!("{kind}|")))
                    .unwrap_or_else(|| {
                        let label = if key.is_empty() { crate::entity_types::type_name(&kind).to_owned() } else { key.clone() };
                        Entry::picked(&label, Make::Place { kind: kind.clone(), key: key.clone() })
                    });
                (en, Some(draft))
            }
        };

        // The values go into the type's sticky draft, which the entry starts from (its turn kept).
        if let Some(mut draft) = draft {
            if let Some(old) = self.create.drafts.get(&draft.kind) {
                draft.yaw = old.yaw;
            }

            self.create.drafts.insert(draft.kind.clone(), draft);
        }

        self.start_making(e, &en);
        format!("Eyedropper: {} — {}", en.label, self.status)
    }
}

/// What an element picks.
enum Picked {
    /// The prefab placed whose part it is (by its key).
    Prefab(String),

    /// A shape drawn from its holder's Inspector: not picked (why).
    Holder(String),

    /// The element as a draft: its type, key and values.
    Item(Draft),
}

fn picked(d: &TileDocument, el: usize) -> Picked {
    let sc = d.tile().tscene();
    let els = sc.doc().elements();

    // A placed prefab's part: the prefab (the nearest placed copy above it).
    let mut up = Some(el);
    while let Some(p) = up {
        if let Some(key) = sc.get(p, wce_tile::project_files::PREFAB_ATTR).filter(|k| !k.is_empty()) {
            return Picked::Prefab(key);
        }

        up = els[p].parent;
    }

    let kind = sc.type_of(el).to_owned();
    if !wce_tile::parents::holders(&kind).is_empty() {
        return Picked::Holder(format!(
            "a {} is drawn from the Inspector of {}: pick that instead",
            wce_tile::parents::label(&kind),
            wce_tile::parents::holders_label(&kind)
        ));
    }

    let key = sc.get(el, if kind == "VFXInstance" { "vfx" } else { "key" }).unwrap_or_default();
    let mut draft = Draft::new(&kind, &key);
    for prop in wce_tile::properties::schema(&kind).unwrap_or(&[]) {
        if NOT_TAKEN.contains(&prop.attr) {
            continue;
        }

        if let Some(v) = sc.get(el, prop.attr) {
            draft.attrs.insert(prop.attr.to_owned(), v);
        }
    }

    if d.tile().placement(el) == wce_tile_editor::tile_document::Placement::Landscape {
        draft.rise = d.tile().ground_offset(el);
    }

    Picked::Item(draft)
}
