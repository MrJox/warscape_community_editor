//! What the Tile tool offers to place: the valid keys of each type (from the game's files and the kit's tables), and a preview of the
//! thing being placed that follows the mouse until a click places it.
//!
//! The preview is drawn from the text that will be inserted (a new instance, a building, a prefab's group), read as a scene of its own: its
//! instances' models, decals and effects, a marker box for the others and the outlines of its polygons, the whole at the cursor (instances
//! standing on the terrain where their surface mode says so). Its entities are not pickable and are not in the document.

use wce_foundation::math::{Double3, Double3x3, Float3, Float4x4, rotation_y, translation};
use wce_scene::render_scene::{Decal, EntityId, MeshInstance, Overlay, Payload, RenderScene, VfxEmitter, overlay_colour};
use wce_tile::ted_scene::TedScene;
use wce_tile::world_transform::{WorldTransform, world_transform};

use super::index::{folder_named_pieces, matrix_of, piece_copy, static_piece, unnamed_piece, vegetation_model};
use super::{TERRAIN, Tile, scene_key};

/// The preview's entities and what they were made from.
#[derive(Default)]
pub(crate) struct Preview {
    text: Vec<u8>,
    items: Vec<PreviewItem>,

    /// Marker boxes and polygon outlines, in metres around the preview's origin.
    lines: Vec<(Float3, Float3)>,
    entities: Vec<EntityId>,
    overlay: EntityId,
    at: Option<(Float3, Float4x4, bool, f32)>,

    /// How far over (under: negative) where it goes it is shown, metres.
    rise: f32,

    /// A brush stroke's: trees come one after the other, where they stay (`Tile::extend_preview`).
    painted: bool,
    scene_key: usize,
}

struct PreviewItem {
    /// Its matrix in metres around the preview's origin, and whether it stands on the terrain.
    local: Float4x4,
    landscape: bool,
    payload: Payload,

    /// A tree, or another plant.
    plant: bool,
}

impl Tile {
    /// The keys an instance of `kind` can have, sorted: the building keys (the kit's `battlefield_buildings` and the folders of building
    /// models), the trees (`species.variant`), the decal models (as TEd writes them, with backslashes), the models of a simple mesh and the
    /// effects. Empty for the other types and without the game's files.
    pub fn key_catalogue(&self, kind: &str) -> Vec<String> {
        let Some(files) = self.files.as_deref() else { return vec![] };
        let mut keys = match kind {
            "BUILDING_INSTANCE" => {
                let prefix = "rigidmodels/buildings/";
                let mut keys = files
                    .list(prefix, ".rigid_model_v2")
                    .into_iter()
                    .filter_map(|p| {
                        let slash = p.rfind('/')?;
                        p.get(prefix.len()..slash).filter(|f| !f.is_empty()).map(str::to_owned)
                    })
                    .collect::<Vec<_>>();
                keys.extend(self.building_db().keys().map(str::to_owned));
                keys
            }

            "VEGETATION_INSTANCE" => ["shrubs", "trees"]
                .iter()
                .flat_map(|dir| {
                    let prefix = format!("battleterrain/vegetation/{dir}/");
                    files
                        .list(&prefix, ".rigid_model_v2")
                        .into_iter()
                        .filter_map(move |p| {
                            let (species, variant) = p.strip_prefix(&prefix)?.strip_suffix(".rigid_model_v2")?.split_once('/')?;
                            (!variant.contains('/')).then(|| format!("{species}.{variant}"))
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),

            "ProjectedDecalInstance" => {
                files.list("rigidmodels/decals/", ".rigid_model_v2").into_iter().map(|p| p.replace('/', "\\")).collect()
            }
            "SIMPLE_MESH_INSTANCE" => files.list("rigidmodels/", ".rigid_model_v2"),
            "VFXInstance" => files
                .list("vfx/", ".xml")
                .into_iter()
                .filter_map(|p| p.strip_prefix("vfx/")?.strip_suffix(".xml").map(str::to_owned))
                .collect(),
            _ => vec![],
        };

        keys.sort_unstable_by_key(|k| k.to_lowercase());
        keys.dedup();
        keys
    }

    /// Shows `text` (an element as `insert_element_text` takes it) at `at` (world metres, on the ground), or nothing (`None`). Reading the
    /// text again only when it changed; moving it is cheap.
    /// `yaw` (degrees about the vertical) turns what `text` shows and `tilt` then turns the result (a surface's, `draft::tilt_to` of its
    /// normal as `draft::tilted` does; the slope's, `Tile::slope_preview_tilt`), the order a click has them in: a matrix of what is there, so
    /// that neither makes it again as a new text would, every frame of an Alt drag or of the mouse going over the ground. `painted`: a brush
    /// stroke's trees, at the origin and not turned, which pop in as they come.
    pub fn set_preview(
        &mut self,
        scene: &mut RenderScene,
        text: Option<&[u8]>,
        at: Float3,
        yaw: f32,
        tilt: Option<Double3x3>,
        painted: bool,
    ) {
        let key = scene_key(scene);
        let gone = self.preview.scene_key != key
            || self.preview.entities.iter().chain([&self.preview.overlay]).any(|&e| e != 0 && scene.find(e).is_none());
        let Some(text) = text else {
            self.clear_preview(scene);
            return;
        };

        if !gone && self.preview.text != text && self.preview.painted && painted {
            self.extend_preview(scene, text, at);
            return;
        }

        if gone || self.preview.text != text {
            self.clear_preview(scene);
            self.build_preview(text);
            self.preview.text = text.to_vec();
            self.preview.scene_key = key;
            self.preview.painted = painted;
            for item in &self.preview.items {
                let e = scene.add(self.layer, item.local, item.payload.clone(), self.source(TERRAIN));
                if let Some(en) = scene.find_mut(e) {
                    en.locked = true;
                    en.transient = true;
                }

                self.preview.entities.push(e);
            }

            let o = Overlay { pickable: false, ..Default::default() };
            self.preview.overlay = scene.add(self.layer, Float4x4::IDENTITY, Payload::Overlay(o), self.source(TERRAIN));
            self.preview.at = None;
        }

        let mut tilt4 = Float4x4::IDENTITY;
        for (row, r) in tilt4.m.iter_mut().zip(tilt.unwrap_or(Double3x3::IDENTITY).m) {
            row[..3].copy_from_slice(&r.map(|v| v as f32));
        }

        let turn = tilt4 * rotation_y(yaw.to_radians());
        // Out of the way of the plant a click just put there, while it grows.
        let hidden = !painted && self.pop_in.growing_at(at);
        if self.preview.at == Some((at, turn, hidden, self.preview.rise)) {
            return;
        }

        self.preview.at = Some((at, turn, hidden, self.preview.rise));
        for (item, &e) in self.preview.items.iter().zip(&self.preview.entities) {
            let mut m = self.preview_matrix(item, at, &turn);
            if hidden {
                for row in &mut m.m[..3] {
                    row[..3].iter_mut().for_each(|v| *v *= 1e-3);
                }
            }

            self.put_preview_item(scene, item, e, m);
        }

        if painted {
            for i in 0..self.preview.items.len() {
                self.pop_in_preview(scene, i);
            }
        }

        let mut o = Overlay { pickable: false, ..Default::default() };
        let gold = overlay_colour(1.0, 0.8, 0.2, 1.0);
        // On the terrain under each end (the parts of a polygon follow the ground; a marker's box stands on it).
        let on_ground = |p: Float3| {
            let p = turn.transform_point(p);
            let (x, z) = (p.x + at.x, p.z + at.z);
            Float3::new(x, self.terrain_height(x, z) + p.y + 0.2 + self.preview.rise, z)
        };

        for &(a, b) in &self.preview.lines {
            o.line(on_ground(a), on_ground(b), gold);
        }

        scene.update_payload(self.preview.overlay, Payload::Overlay(self.shown_overlay(o)));
    }

    /// How far over (under: negative) where it goes the preview is shown, metres, from the next [`Self::set_preview`] on.
    pub fn set_preview_rise(&mut self, rise: f32) {
        self.preview.rise = rise;
    }

    /// A brush stroke's preview with other trees planted: those that stay keep their entities (and go on growing), the new ones pop in.
    fn extend_preview(&mut self, scene: &mut RenderScene, text: &[u8], at: Float3) {
        let (items, lines) = self.preview_parts(text, true);
        let mut old =
            std::mem::take(&mut self.preview.items).into_iter().zip(std::mem::take(&mut self.preview.entities)).collect::<Vec<_>>();
        let mut added = vec![];
        // The trees a stroke adds come after those it has, so what stays is found at the front.
        let mut gone = vec![];
        old.reverse();
        for item in items {
            let mut same = None;
            while let Some((o, e)) = old.pop() {
                if o.local == item.local && o.payload == item.payload {
                    same = Some(e);
                    break;
                }

                gone.push(e);
            }

            let e = same.unwrap_or_else(|| {
                let e = scene.add(self.layer, Float4x4::IDENTITY, item.payload.clone(), self.source(TERRAIN));
                self.put_preview_item(scene, &item, e, self.preview_matrix(&item, at, &Float4x4::IDENTITY));
                if let Some(en) = scene.find_mut(e) {
                    en.locked = true;
                    en.transient = true;
                }

                added.push(self.preview.items.len());
                e
            });
            self.preview.items.push(item);
            self.preview.entities.push(e);
        }

        gone.extend(old.into_iter().map(|(_, e)| e));
        scene.remove_ids(&gone);
        self.preview.lines = lines;
        self.preview.text = text.to_vec();
        for i in added {
            self.pop_in_preview(scene, i);
        }
    }

    /// Where the preview's item stands with the preview at `at`, turned by `turn` (a plant not tilted yet).
    fn preview_matrix(&self, item: &PreviewItem, at: Float3, turn: &Float4x4) -> Float4x4 {
        let mut m = *turn * item.local;
        let (x, z) = (m.m[0][3] + at.x, m.m[2][3] + at.z);
        m.m[0][3] = x;
        m.m[2][3] = z;
        // A landscape item stands on the terrain wherever it is, its height in the text aside, as placing puts it (`place_text`).
        m.m[1][3] = self.preview.rise + if item.landscape { self.terrain_height(x, z) } else { m.m[1][3] + at.y };
        self.on_context_lf(m)
    }

    /// The preview's entity `e` at `m`; a plant as it will be drawn once placed: tilted to the ground about its foot, its untilted matrix
    /// in POSITION5..7 (without it the leaves have no place of their own, and it showed as bare as a stick).
    fn put_preview_item(&self, scene: &mut RenderScene, item: &PreviewItem, e: EntityId, m: Float4x4) {
        if !item.plant {
            scene.update_world(e, m);
            return;
        }

        let foot = Float3::new(m.m[0][3], m.m[1][3], m.m[2][3]);
        let tilt = self.terrain_tilt(foot.x, foot.z);
        scene.update_size(e, m, Some(super::vegetation::untilted_rows(&m)));
        scene.update_world(e, translation(foot) * tilt * translation(foot * -1.0) * m);
    }

    /// The preview's item `i`, just put in its place, grows to its size.
    fn pop_in_preview(&mut self, scene: &mut RenderScene, i: usize) {
        let (e, plant) = (self.preview.entities[i], self.preview.items[i].plant);
        if let Some(w) = scene.find(e).map(|en| en.world) {
            self.pop_in.start(scene, e..e + 1, Float3::new(w.m[0][3], w.m[1][3], w.m[2][3]), plant);
        }
    }

    fn clear_preview(&mut self, scene: &mut RenderScene) {
        if self.preview.overlay != 0 {
            self.preview.entities.push(self.preview.overlay);
        }

        scene.remove_ids(&self.preview.entities);
        self.preview = super::preview::Preview { rise: self.preview.rise, ..Default::default() };
    }

    /// The preview's parts from the text: every instance of it, relative to its root element.
    fn build_preview(&mut self, text: &[u8]) {
        let (items, lines) = self.preview_parts(text, true);
        self.preview.items = items;
        self.preview.lines = lines;
    }

    /// The models `text` draws (an element as `insert_element_text` takes it), in metres around its root element: what a thumbnail shows.
    pub fn model_parts(&self, text: &[u8]) -> Vec<(Float4x4, MeshInstance)> {
        self.preview_parts(text, false)
            .0
            .into_iter()
            .filter_map(|it| match it.payload {
                Payload::MeshInstance(mi) => Some((it.local, mi)),
                _ => None,
            })
            .collect()
    }

    /// Everything `text` draws (models, decals, effects, lights), in metres around its root element: what a thumbnail shows.
    pub fn item_parts(&self, text: &[u8]) -> Vec<(Float4x4, Payload)> {
        self.preview_payloads(text)
    }

    /// What `text` draws, in metres around its root element.
    pub(super) fn preview_payloads(&self, text: &[u8]) -> Vec<(Float4x4, Payload)> {
        self.preview_parts(text, false).0.into_iter().map(|it| (it.local, it.payload)).collect()
    }

    /// [`Self::preview_payloads`] and the outlines; `placed`: a plant as it shows once placed, its key converted for the shown list's climate
    /// (`Tile::vegetation_instance_model`).
    fn preview_parts(&self, text: &[u8], placed: bool) -> (Vec<PreviewItem>, Vec<(Float3, Float3)>) {
        let Ok(mini) = TedScene::parse_any(text.to_vec()) else { return (vec![], vec![]) };
        let unit = self.unit();
        let els = mini.doc().elements();
        let Some(root) = (0..els.len()).find(|&e| els[e].parent.is_none()) else { return (vec![], vec![]) };
        let origin = world_transform(&mini, root).position;
        let mut items = vec![];
        let mut lines = vec![];
        for (e, el) in els.iter().enumerate() {
            if matches!(el.name.as_str(), "point" | "points" | "children") || mini.position(e).is_none() {
                continue;
            }

            let w = world_transform(&mini, e);
            let w = WorldTransform { position: w.position - origin, ..w };
            let scale = mini.scale(e).unwrap_or(Double3::new(1.0, 1.0, 1.0));
            let local = matrix_of(&w, unit, Some(scale * (1.0 / unit)));
            let at = Float3::new(local.m[0][3], local.m[1][3], local.m[2][3]);
            let landscape = mini.doc().get(e, "surface_mode").is_none_or(|m| m == "MSM_LANDSCAPE");
            let get = |k: &str| mini.doc().get(e, k).filter(|v| !v.is_empty());

            // Polygons: their outline.
            let points = mini.polygon_points(e);
            if !points.is_empty() {
                let world = points
                    .iter()
                    .filter_map(|&p| mini.point_position(p))
                    .map(|v| {
                        let p = w.position + w.rotation * v;
                        Float3::new((p.x / unit) as f32, (p.y / unit) as f32, (p.z / unit) as f32)
                    })
                    .collect::<Vec<_>>();
                let closed = mini.doc().get(e, "polygon_closed").is_none_or(|v| v != "0") && !wce_tile::splines::is_spline(mini.type_of(e));
                for i in 0..world.len() {
                    if i + 1 < world.len() || (closed && world.len() > 2) {
                        lines.push((world[i], world[(i + 1) % world.len()]));
                    }
                }

                continue;
            }

            let models = match mini.type_of(e) {
                "BUILDING_INSTANCE" => get("key")
                    .map(|k| {
                        let level = get("destruction_level").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
                        self.preview_building(&k, level)
                    })
                    .unwrap_or_default(),
                "VEGETATION_INSTANCE" => get("key")
                    .and_then(|k| {
                        let model = |k: &str| vegetation_model(self.files.as_deref(), k);
                        placed.then(|| model(&self.converted_vegetation_key(&k))).flatten().or_else(|| model(&k))
                    })
                    .into_iter()
                    .collect(),
                "SIMPLE_MESH_INSTANCE" => get("key")
                    .map(|k| k.replace('\\', "/").to_lowercase())
                    .filter(|p| self.files.as_deref().is_some_and(|f| f.exists(p)))
                    .into_iter()
                    .collect(),
                _ => vec![],
            };

            let payloads = match mini.type_of(e) {
                "ProjectedDecalInstance" => get("key")
                    .map(|k| Payload::Decal(Decal { model: k.replace('\\', "/"), tiled: false, opacity: 1.0, parallax: 0.0 }))
                    .into_iter()
                    .collect(),
                "POINT_LIGHT_INSTANCE" => vec![Payload::PointLight(super::view::point_light_of(mini.doc(), e, 0.0))],
                "VFXInstance" => get("vfx")
                    .map(|effect| {
                        let scale = get("scale").and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(1.0) / unit;
                        Payload::VfxEmitter(VfxEmitter { effect, scale: scale as f32, mesh: None, started: false })
                    })
                    .into_iter()
                    .collect(),
                kind => models
                    .into_iter()
                    .map(|model| {
                        // A tree's leaves need "nothing dissolved" (see `add_item_entities`).
                        let p4 = if kind == "VEGETATION_INSTANCE" { [0.5, 1.0, 0.0, 1000.0] } else { MeshInstance::default().p4 };
                        Payload::MeshInstance(MeshInstance { model, lod: true, p4, ..Default::default() })
                    })
                    .collect::<Vec<_>>(),
            };

            // A marker where nothing is drawn, and around an effect (a torch's flame is a few centimetres) and a light (it lights, it has no shape).
            if payloads.is_empty() || matches!(mini.type_of(e), "VFXInstance" | "POINT_LIGHT_INSTANCE") {
                let h = 1.0;
                for (a, b) in box_edges(Float3::new(at.x - h, at.y, at.z - h), Float3::new(at.x + h, at.y + 2.0 * h, at.z + h)) {
                    lines.push((a, b));
                }
            }

            for payload in payloads {
                items.push(PreviewItem { local, landscape, payload, plant: mini.type_of(e) == "VEGETATION_INSTANCE" });
            }
        }

        (items, lines)
    }

    /// A building's standing pieces: the document's when it uses the key, else its folder's intact pieces.
    /// A building's piece models at a destruction level (0: intact; as the scene draws one, `view::piece_model`: a generated fence the road
    /// destroyed shows destroyed).
    pub(super) fn preview_building(&self, key: &str, level: i64) -> Vec<String> {
        if let Some(m) = self.building_model(key).filter(|m| m.ok) {
            return m
                .pieces
                .iter()
                .enumerate()
                .map(|(i, p)| self.piece_file(p, level, m.piece_levels.get(i).copied().unwrap_or(m.levels)))
                .collect();
        }

        let Some(files) = self.files.as_deref() else { return vec![] };
        let folder = format!("rigidmodels/buildings/{}/", key.to_lowercase());
        let named = folder_named_pieces(&folder, |l| files.read(l).ok());
        let all = files.list(&folder, ".rigid_model_v2");
        let all = all.iter().filter(|p| !unnamed_piece(p, named.as_ref())).collect::<Vec<_>>();
        let levels = all.iter().map(|p| wce_walls::pieces::level_of(p)).max().unwrap_or(1).max(1);
        all.iter()
            .filter(|p| {
                let file = &p[p.rfind('/').map_or(0, |s| s + 1)..];
                static_piece(file) && (!file.contains("destruct") || file.contains("destruct01")) && !piece_copy(p, |q| files.exists(q))
            })
            .map(|p| self.piece_file(p, level, levels))
            .collect()
    }
}

/// The 12 edges of a box.
fn box_edges(lo: Float3, hi: Float3) -> Vec<(Float3, Float3)> {
    let c = |i: u8| {
        Float3::new(if i & 1 != 0 { hi.x } else { lo.x }, if i & 2 != 0 { hi.y } else { lo.y }, if i & 4 != 0 { hi.z } else { lo.z })
    };
    let mut out = vec![];
    for i in 0..8u8 {
        for bit in [1u8, 2, 4] {
            if i & bit == 0 {
                out.push((c(i), c(i | bit)));
            }
        }
    }

    out
}
