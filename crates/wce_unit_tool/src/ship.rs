//! A ship's definition, drawn as the ship it is: not worn by a soldier (its pieces are static meshes on bones of its own, which a soldier's
//! skeleton scattered) but assembled as the game assembles a ship (`assemble_ship_with`: its pieces intact, a part on every point of a
//! list), with what its naval unit's logic adds (oars, weapons: `ShipModel::with_parts`), as rigid meshes, its sails at rest, its ropes as
//! the file has them. It floats on the stage's sea: its origin is its waterline. The camera frames it once its models are in.
//!
//! A click picks the nearest part under the cursor from the parts' triangles (the renderer picks only rigid meshes, not the sails or the
//! skinned shields); the selection outlines the selected node's rigid parts as a building's (their entities' items name the parts) and its
//! skinned parts and sails through a mask of their triangles, as the soldiers' are.

use std::sync::Arc;

use wce_editor::editor::Editor;
use wce_formats::variant_mesh::{NodePath, VariantMeshFile};
use wce_foundation::math::{Float3, Float4x4, scaling, translation};
use wce_render::cloth_sim::{ClothSim, FLAG_CLIP_DISTANCE, ship_wind};
use wce_render::model_cache::State;
use wce_render::ship_flags::FlagCloth;
use wce_render::ship_model::{ShipModel, ShipPart, part_meshes};
use wce_render::skinned_geometry::{PartGeometry, ray_triangle};
use wce_render::unit_assembly::{AssembledPart, Pins, Reader, assemble_ship_with};
use wce_render::unit_catalog::{UnitCatalog, variant_path};
use wce_scene::render_scene::{
    DocumentId, EntityId, FactionColours, LayerId, MODEL_ROPES_SUFFIX, MODEL_SKINNED_SUFFIX, MeshInstance, Overlay, Payload, RopeLine,
    Ropes, SKINNED_NO_OFFSET, SkinnedInstance, SkinnedPart, SourceRef,
};

use super::figures::{Shown, Span};
use super::{UnitTool, document, hash_of};

/// A ship part's entities have item `SHIP_ITEM + its index` (the ground and soldiers are 0, the outline's mask 1).
const SHIP_ITEM: u64 = 1000;

/// The item of the outline's mask of the selected skinned parts and sails.
const SHIP_MASK_ITEM: u64 = 2;

/// The ship's cloth flags' item: not a part of its definition (a click on one picks nothing).
const SHIP_FLAG_ITEM: u64 = 3;

/// The sails' palette at rest: every cloth bone where the file has it (as the tile's references draw a sail without its cloth).
const SAIL_BONES: usize = 4096;

/// How an entity of a ship's part moves: as a whole, with its cloth's bones, or as its cloth's ropes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moves {
    Whole,
    Sail,
    Ropes,
}

/// A sail model's cloth and its palette of the moment.
struct Sail {
    /// The part's model: a ship made again keeps the cloth of a part that is still there.
    model: String,
    cloth: ClothSim,
    palette: Arc<Vec<[f32; 12]>>,
}

/// What the tool knows of the open definition as a ship.
#[derive(Default)]
pub(super) struct ShipState {
    /// The open definition is a ship's.
    pub on: bool,

    /// A whole ship is shown, on the sea: not a part of one that no ship references.
    pub afloat: bool,

    /// Its naval unit (a `main_units` key), for its logic: oars, weapons. None: the pieces alone.
    pub unit: Option<String>,

    /// No row names the file: the unit is the one whose ship's definition is named most like it.
    pub guessed: bool,

    /// The open file is a part of a ship (its sails) opened from within it: the ship's definition, shown with it where it is.
    pub host: Option<String>,
    pub(super) model: Option<ShipModel>,

    /// What the model was made from.
    key: Option<u64>,

    /// Its parts' entities: each with its part and how it moves.
    entities: Vec<(EntityId, usize, Moves)>,

    /// Where the ship is, on the waves of the moment (its space to the scene's), once it was placed.
    place: Option<Float4x4>,

    /// Per part, its sails' cloth; none while the ship is held still.
    sails: Vec<Option<Sail>>,

    /// When the cloth was last run (the editor's clock).
    time: Option<f32>,

    /// The ship is shown held still.
    still: bool,

    /// What it spans (scene units), found once its models are in.
    pub(super) span: Option<(Float3, Float3)>,
    pub(super) framed: bool,
    rest: Option<Arc<Vec<[f32; 12]>>>,

    /// The outline's selection as last set.
    outlined: Option<Option<NodePath>>,

    /// Looked at with the unit tables read (a ship is told by them).
    pub checked: bool,

    /// The outline's mask of the selected skinned parts and sails (the renderer outlines rigid meshes only), in the ship's space, and
    /// the sails' palettes it was made with.
    mask: Option<EntityId>,
    mask_sails: Vec<(usize, Arc<Vec<[f32; 12]>>)>,

    /// Its cloth flags in motion and their entities, while the camera is near enough (`ship_flags`).
    flags: Vec<FlagCloth>,
    flag_entities: Vec<EntityId>,
}

/// Whether a definition is a ship's: a `unit_variants_ships` row names it, or its slots are pieces with damage states (`_dm1`).
pub(super) fn is_ship(catalog: Option<&UnitCatalog>, path: &str, tree: &VariantMeshFile) -> bool {
    catalog.is_some_and(|c| c.ships.iter().any(|s| variant_path(&s.variant) == path))
        || tree.root.slots.iter().any(|s| s.name.to_lowercase().ends_with("_dm1"))
}

/// Whether a file is under the ships' models (`variantmeshes/_variantmodels/ships/`): a ship's part, never a soldier's.
fn in_ships_folder(path: &str) -> bool {
    path.contains("/_variantmodels/ships/")
}

/// Where the game's wind comes from: it blows along +Z, the way the ship heads here (degrees from +Z towards +X, as the sun's).
pub(super) const WIND_FROM: f32 = 180.0;

/// The rotation of a ship (rows, model to world) that has the game's wind as this one has it from `from`: the game turns the ships, never
/// the wind, so the sails do as on a ship of that heading.
fn turned_to_wind(rows: [[f32; 3]; 3], from: f32) -> [[f32; 3]; 3] {
    let (sin, cos) = (from - WIND_FROM).to_radians().sin_cos();
    let [x, y, z] = rows;
    [[0, 1, 2].map(|c| cos * x[c] - sin * z[c]), y, [0, 1, 2].map(|c| sin * x[c] + cos * z[c])]
}

impl UnitTool {
    /// A document opened: whether it is a ship's, and the naval unit whose ship it is.
    pub(super) fn ship_opened(&mut self, e: &mut Editor, path: &str) {
        self.clear_ship(e);
        let Some(tree) = document(e).map(|d| d.tree()) else { return };
        // A part of a ship (its sails) opened from within the ship stays on it; picked on its own, it is shown alone.
        let whole = is_ship(self.catalog.as_deref(), path, &tree);
        let host = self.trail.first().filter(|_| !whole).and_then(|from| {
            let ship = VariantMeshFile::parse(e.vfs()?.read(&from.path).ok()?).ok()?;
            is_ship(self.catalog.as_deref(), &from.path, &ship).then(|| from.path.clone())
        });
        let afloat = whole || host.is_some();
        let on = afloat || in_ships_folder(path);
        // The naval unit whose ship it is; else the one whose ship's definition is named most like it (a culture's copy of a base file:
        // `att_shp_dromon_melee_heavy_er` for `att_shp_dromon_melee_heavy`).
        let name = host
            .as_deref()
            .unwrap_or(path)
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".variantmeshdefinition")
            .to_lowercase();
        let found = self.catalog.as_ref().and_then(|c| {
            let common = |v: &str| v.to_lowercase().bytes().zip(name.bytes()).take_while(|(a, b)| a == b).count();
            let shown = host.as_deref().unwrap_or(path);
            let (entry, guessed) = match c.ships.iter().find(|s| variant_path(&s.variant) == shown) {
                Some(entry) => (entry, false),
                None => (
                    c.ships
                        .iter()
                        .filter(|s| common(&s.variant) >= 8)
                        .max_by_key(|s| (common(&s.variant), std::cmp::Reverse(s.variant.len())))?,
                    true,
                ),
            };
            let mut units: Vec<&String> = c.naval_units.iter().filter(|(_, n)| n.naval_unit == entry.unit).map(|(k, _)| k).collect();
            units.sort();
            units.first().map(|u| ((*u).clone(), guessed, entry.faction.clone()))
        });
        let checked = self.catalog.is_some();
        let (unit, guessed) = match found {
            Some((unit, guessed, faction)) => {
                if on && !faction.is_empty() && self.trail.is_empty() && !self.settings.preview.contains_key(path) {
                    self.faction = faction;
                }

                // Oars and weapons are the whole ship's.
                if afloat { (Some(unit), guessed) } else { (None, false) }
            }
            None => (None, false),
        };
        self.ship = ShipState { on, afloat, unit, guessed, host, checked, ..ShipState::default() };
    }

    fn clear_ship_parts(&mut self, e: &mut Editor) {
        let ids: Vec<EntityId> = self.ship.entities.drain(..).map(|(id, ..)| id).collect();
        e.scene.remove_ids(&ids);
    }

    pub(super) fn clear_ship(&mut self, e: &mut Editor) {
        self.clear_ship_parts(e);
        self.clear_flags(e);
        self.ship.sails.clear();
        self.ship.time = None;
        self.ship.place = None;
        if let Some(m) = self.ship.mask.take() {
            e.scene.remove_ids(&[m]);
        }

        self.ship.model = None;
        self.ship.key = None;
        self.ship.outlined = None;
    }

    /// The editor's selection was taken away: the outline is set again when the tool next updates.
    pub(super) fn ship_selection_lost(&mut self) {
        self.ship.outlined = None;
    }

    /// The ship's node of a part entity's item.
    pub(super) fn ship_node_of(&self, item: u64) -> Option<NodePath> {
        let k = usize::try_from(item.checked_sub(SHIP_ITEM)?).ok()?;
        self.ship.model.as_ref()?.parts.get(k)?.node.clone()
    }

    /// Per frame: the ship made again when its definition or pins changed, placed, framed and outlined.
    pub(super) fn update_ship(&mut self, e: &mut Editor) {
        let Some(id) = (self.doc != 0).then_some(self.doc) else { return };
        let (Some(vfs), Some(catalog)) = (e.vfs().cloned(), self.catalog.clone()) else { return };
        let Some(d) = document(e) else { return };
        let (tree, version, path) = (d.tree(), d.version(), d.source().vfs_path.clone());
        let edited = d.xml().save();
        let pins = self.effective_pins();
        let key = hash_of(&(
            version,
            id,
            format!("{:?}", pins.slots.iter().collect::<std::collections::BTreeMap<_, _>>()),
            &self.selected.as_ref().filter(|_| self.isolate),
            &self.ship.unit,
            &self.faction,
            self.seed,
        ));
        if self.ship.key != Some(key) {
            let read = |p: &str| if p == path { Some(edited.clone()) } else { vfs.read(p).ok() };
            // A ship's part on the ship that references it, pinned where it does; else the file itself.
            let host = self.ship.host.as_deref().and_then(|h| Some((h, VariantMeshFile::parse(vfs.read(h).ok()?).ok()?)));
            let mut parts = match &host {
                Some((_, ship)) => {
                    let focus = Pins { focus: Some(path.clone()), show_focus: true, ..pins.clone() };
                    assemble_ship_with(&read, ship, self.seed, &focus)
                }

                None => assemble_ship_with(&read, &tree, self.seed, &pins),
            };
            if self.isolate
                && let Some(sel) = &self.selected
            {
                parts.parts.retain(|p| p.node.as_ref().is_some_and(|n| n.starts_with(sel)));
            }

            self.missing.clone_from(&parts.missing);
            let shown = host.as_ref().map_or(self.preview_path.as_str(), |(h, _)| h);
            let name = shown.rsplit('/').next().unwrap_or_default().trim_end_matches(".variantmeshdefinition").to_owned();
            let model = ShipModel::with_parts(&read, &catalog, self.ship.unit.as_deref(), &self.faction, &name, parts, self.seed);
            let hosted = host.is_some();
            self.clear_ship_parts(e);
            if let Some(m) = self.ship.mask.take() {
                e.scene.remove_ids(&[m]);
            }

            e.scene.remove_ids(&self.ship.flag_entities);
            self.ship.flag_entities.clear();
            self.ship.flags.clear();
            self.ship.model = Some(model);
            self.ship.key = Some(key);
            self.ship.outlined = None;
            self.worn = Some(version);
            if hosted { "shown on the ship it was opened from" } else { "drawn as a ship" }.clone_into(&mut self.worn_how);
        }

        let Some(layer) = self.layer.filter(|(doc, l)| *doc == id && e.scene.layer(*l).is_some()).map(|(_, l)| l).or_else(|| {
            let l = e.scene.add_layer(id, "unit preview");
            self.layer = Some((id, l));
            Some(l)
        }) else {
            return;
        };

        let units = e.scene.game_units.max(1e-3);
        if self.ship.span.is_none() {
            self.ship.span = self.ship_bounds(e, units);
        }

        self.move_ship(e, units);
        self.place_parts(e, id, layer);
        self.update_flags(e, id, layer, units);
        if !self.ship.framed
            && let Some(radius) = self.ship_radius(e, units)
        {
            self.ship.framed = true;
            if let Some((lo, hi)) = self.ship.span.filter(|_| !self.ship.afloat) {
                e.viewport.controller().set_orbit(std::f32::consts::PI + 0.7, 0.3, radius * 3.0, (lo + hi) * 0.5);
                self.outline_ship(e, id, layer);
                return;
            }

            e.viewport.controller().set_orbit(std::f32::consts::PI + 0.7, 0.3, radius * 1.7, Float3::new(0.0, radius * 0.25, 0.0));
        }

        self.outline_ship(e, id, layer);
    }

    /// Where the wind comes from: as moved, else the game's.
    pub(super) fn wind_from(&self) -> f32 {
        self.view.wind.unwrap_or(WIND_FROM)
    }

    /// One frame of the ship's motion: where the waves lift it, and its sails' cloth in the wind of its heading. Held still, it is level
    /// and its sails are as the file has them.
    fn move_ship(&mut self, e: &mut Editor, units: f32) {
        let level = scaling(1.0 / units);
        let still = self.settings.ship_still;
        if self.ship.still != still {
            // Its ropes are other entities when they move.
            self.clear_ship_parts(e);
            self.ship.still = still;
            self.ship.outlined = None;
        }

        let Some(model) = &self.ship.model else { return };
        if still {
            self.ship.sails.clear();
            self.ship.time = None;
            self.ship.place = Some(level);
            return;
        }

        let t = e.clock.time() as f32;
        let dt = self.ship.time.replace(t).map_or(0.0, |was| (t - was).max(0.0));
        let on_sea = self.ship.afloat && !self.settings.no_ground;
        let renderer = if on_sea { e.renderer().map(|r| &*r) } else { None };
        let wave = |x: f32, z: f32| {
            let p = level.transform_point(Float3::new(x, 0.0, z));
            renderer.and_then(|r| r.sea_wave_height(p.x, p.z)).unwrap_or(0.0) * units
        };
        let on_waves = if renderer.is_some() { model.afloat(&wave) } else { Float4x4::IDENTITY };
        self.ship.place = Some(level * on_waves);

        let rows = [0, 1, 2].map(|r| [on_waves.m[r][0], on_waves.m[r][1], on_waves.m[r][2]]);
        let wind = ship_wind(turned_to_wind(rows, self.wind_from()));
        self.ship.sails.resize_with(model.parts.len(), || None);
        for (k, (part, sail)) in model.parts.iter().zip(&mut self.ship.sails).enumerate() {
            let Some(rig) = &part.cloth else {
                *sail = None;
                continue;
            };
            if sail.as_ref().is_none_or(|s| s.model != part.model) {
                let cloth = ClothSim::new(rig, self.seed.wrapping_add(k as u64));
                *sail = Some(Sail { model: part.model.clone(), palette: Arc::new(cloth.palette()), cloth });
            }

            if let Some(s) = sail {
                s.cloth.update(dt, t, wind);
                let palette = s.cloth.palette();
                if *s.palette != palette {
                    s.palette = Arc::new(palette);
                }
            }
        }
    }

    /// The ship's parts where they are this frame: put in the scene when they aren't, else moved.
    fn place_parts(&mut self, e: &mut Editor, id: DocumentId, layer: LayerId) {
        let Some(place) = self.ship.place else { return };
        let Some(model) = &self.ship.model else { return };
        let rowing = !self.ship.still && !self.settings.oars_still;
        let t = e.clock.time() as f32;
        if self.ship.entities.is_empty() {
            let rest = self.ship.rest.get_or_insert_with(at_rest).clone();
            for (k, p) in model.parts.iter().enumerate() {
                let world = place * ShipModel::part_at(p, t, rowing);
                let source = SourceRef { doc: id, item: SHIP_ITEM + k as u64 };
                let sail = self.ship.sails.get(k).and_then(Option::as_ref);
                for (moves, payload) in payloads(p, &rest, model.faction_colours, sail) {
                    self.ship.entities.push((e.scene.add(layer, world, payload, source), k, moves));
                }
            }

            return;
        }

        if self.ship.still {
            return;
        }

        for &(entity, k, moves) in &self.ship.entities {
            let Some(p) = model.parts.get(k) else { continue };
            let world = place * ShipModel::part_at(p, t, rowing);
            let sail = self.ship.sails.get(k).and_then(Option::as_ref);
            match (moves, sail, e.scene.find(entity).map(|en| &en.payload)) {
                (Moves::Ropes, Some(s), _) => e.scene.update_ropes(entity, world, ropes_of(p, &s.cloth)),
                (Moves::Sail, Some(s), Some(Payload::SkinnedInstance(i))) => {
                    let instance = SkinnedInstance { palette: s.palette.clone(), ..i.clone() };
                    e.scene.update_pose(entity, world, instance);
                }

                _ => e.scene.update_world_quiet(entity, world),
            }
        }
    }

    fn clear_flags(&mut self, e: &mut Editor) {
        e.scene.remove_ids(&self.ship.flag_entities);
        self.ship.flag_entities.clear();
        self.ship.flags.clear();
    }

    /// The ship's cloth flags, one drawn frame on: in the scene while the camera is within `naval_flag_wind_clip_distance` of the ship
    /// (game units), each stepped by its wind unless the ship is held still. A flag's marker is carried by the ship, the flag keeps the
    /// marker's own rotation (`NAVAL_FLAG_INSTANCE::draw`): it doesn't roll with the ship.
    fn update_flags(&mut self, e: &mut Editor, id: DocumentId, layer: LayerId, units: f32) {
        let Some(place) = self.ship.place else { return };
        let Some(model) = &self.ship.model else { return };
        let origin = place.transform_point(Float3::default());
        let near = wce_foundation::math::length(origin - e.viewport.camera().eye) * units <= FLAG_CLIP_DISTANCE;
        if !near || model.flags.is_empty() {
            if !self.ship.flag_entities.is_empty() {
                self.clear_flags(e);
            }

            return;
        }

        if self.ship.flags.len() != model.flags.len() {
            self.ship.flags =
                model.flags.iter().enumerate().map(|(k, f)| FlagCloth::new(f, self.seed.wrapping_add(0xF1A6 + k as u64))).collect();
        }

        let t = e.clock.time() as f32;
        for cloth in self.ship.flags.iter_mut().filter(|_| !self.ship.still) {
            cloth.step(t);
        }

        let world_of = |marker: &Float4x4| {
            let mut turn = *marker;
            let at = place.transform_point(Float3::new(turn.m[0][3], turn.m[1][3], turn.m[2][3]));
            (turn.m[0][3], turn.m[1][3], turn.m[2][3]) = (0.0, 0.0, 0.0);
            translation(at) * scaling(1.0 / units) * turn
        };

        if self.ship.flag_entities.is_empty() {
            for (flag, cloth) in model.flags.iter().zip(&self.ship.flags) {
                let payload = Payload::MeshInstance(MeshInstance {
                    model: flag.model.clone(),
                    faction_colours: Some(FactionColours { colours: flag.colours, flags_only: false }),
                    cloth: Some(cloth.frame(flag)),
                    ..MeshInstance::default()
                });
                let source = SourceRef { doc: id, item: SHIP_FLAG_ITEM };
                self.ship.flag_entities.push(e.scene.add(layer, world_of(&flag.marker), payload, source));
            }
        } else {
            for ((entity, flag), cloth) in self.ship.flag_entities.iter().zip(&model.flags).zip(&self.ship.flags) {
                e.scene.update_cloth(*entity, world_of(&flag.marker), cloth.positions.clone());
            }
        }
    }

    /// Whether anything of it moves: a ship on the sea, or a part with cloth of its own.
    pub(super) fn ship_can_move(&self) -> bool {
        self.ship.afloat || self.ship.model.as_ref().is_some_and(|m| m.parts.iter().any(|p| p.cloth.is_some()))
    }

    /// Whether a part of it rows.
    pub(super) fn ship_has_oars(&self) -> bool {
        self.ship.model.as_ref().is_some_and(|m| m.parts.iter().any(|p| p.row.is_some()))
    }

    /// The faction colours the ship is drawn with, once it is made.
    pub(super) fn ship_colours(&self) -> Option<[[f32; 3]; 4]> {
        let model = self.ship.model.as_ref()?;
        Some(model.faction_colours)
    }

    /// A ship part's triangles, as drawn this frame, with the ship at `place`.
    fn ship_triangles(&mut self, e: &Editor, k: usize, place: &Float4x4) -> Vec<[Float3; 3]> {
        let Some(p) = self.ship.model.as_ref().and_then(|m| m.parts.get(k)).cloned() else { return vec![] };
        if !(p.what.solid || p.what.skinned || p.what.cloth) {
            return vec![];
        }

        let Some(g) = self.geometry_of(e, &p.model) else { return vec![] };
        let rest = self.ship.rest.get_or_insert_with(at_rest).clone();
        let rowing = !self.ship.still && !self.settings.oars_still;
        let world = *place * ShipModel::part_at(&p, e.clock.time() as f32, rowing);
        let palette = self.ship.sails.get(k).and_then(Option::as_ref).map_or(&rest, |s| &s.palette);
        g.triangles(&ShipModel::rest_part(&p), &world, palette, &rest)
    }

    /// The ship's place this frame, or level before it has one.
    fn ship_place(&self, e: &Editor) -> Float4x4 {
        self.ship.place.unwrap_or_else(|| scaling(1.0 / e.scene.game_units.max(1e-3)))
    }

    /// The outline's mask on the ship as it moves: carried with it, and made again when the cloth of a sail in it moved.
    fn move_mask(&mut self, e: &mut Editor) {
        let (Some(mask), Some(place)) = (self.ship.mask, self.ship.place) else { return };
        let Some(world) = e.scene.find(mask).map(|m| m.world) else { return };
        let now = |k: usize| self.ship.sails.get(k).and_then(Option::as_ref).map(|s| &s.palette);
        if self.ship.mask_sails.iter().any(|(k, was)| now(*k).is_some_and(|p| !Arc::ptr_eq(p, was))) {
            let overlay = self.mask_of_selected(e);
            e.scene.update_payload(mask, Payload::Overlay(overlay));
        }

        if world != place {
            e.scene.update_world(mask, place);
        }
    }

    /// The parts of the selected node.
    fn selected_parts(&self) -> Vec<usize> {
        let (Some(sel), Some(model)) = (&self.selected, &self.ship.model) else { return vec![] };
        let of_node = |k: &usize| model.parts[*k].node.as_ref().is_some_and(|n| n.starts_with(sel));
        (0..model.parts.len()).filter(of_node).collect()
    }

    /// The selected skinned parts and sails as a mask, in the ship's space.
    fn mask_of_selected(&mut self, e: &Editor) -> Overlay {
        let mut overlay = Overlay { pickable: false, selection_mask: true, own_buffer: true, ..Default::default() };
        self.ship.mask_sails.clear();
        for k in self.selected_parts() {
            if !self.ship.model.as_ref().is_some_and(|m| m.parts[k].what.skinned || m.parts[k].what.cloth) {
                continue;
            }

            for t in self.ship_triangles(e, k, &Float4x4::IDENTITY) {
                overlay.triangle(t[0], t[1], t[2], 0xffff_ffff);
            }

            if let Some(s) = self.ship.sails.get(k).and_then(Option::as_ref) {
                self.ship.mask_sails.push((k, s.palette.clone()));
            }
        }

        overlay
    }

    /// The selection outlines the selected node's parts: the rigid ones by their entities (the renderer outlines those), the skinned ones
    /// and sails by a mask of their triangles.
    fn outline_ship(&mut self, e: &mut Editor, id: DocumentId, layer: LayerId) {
        if self.ship.outlined.as_ref() == Some(&self.selected) {
            self.move_mask(e);
            return;
        }

        let Some(model) = &self.ship.model else { return };
        self.ship.outlined = Some(self.selected.clone());
        let rigid = |k: &usize| model.parts[*k].what.solid || model.parts[*k].what.ropes;
        let mut items: Vec<SourceRef> =
            self.selected_parts().into_iter().filter(rigid).map(|k| SourceRef { doc: id, item: SHIP_ITEM + k as u64 }).collect();
        let overlay = self.mask_of_selected(e);
        let place = self.ship_place(e);
        let mask_ref = SourceRef { doc: id, item: SHIP_MASK_ITEM };
        if overlay.triangles.is_empty() {
            if let Some(m) = self.ship.mask.take() {
                e.scene.remove_ids(&[m]);
            }
        } else {
            match self.ship.mask.filter(|&m| e.scene.find(m).is_some()) {
                Some(m) => {
                    e.scene.update_payload(m, Payload::Overlay(overlay));
                    e.scene.update_world(m, place);
                }

                None => self.ship.mask = Some(e.scene.add(layer, place, Payload::Overlay(overlay), mask_ref)),
            }

            items.push(mask_ref);
        }

        if items.is_empty() {
            if e.selection.items().iter().any(|r| r.doc == id) {
                e.selection.clear();
            }

            return;
        }

        e.selection.set(items[0]);
        for r in &items[1..] {
            e.selection.add(*r);
        }
    }

    /// The bounds of the parts whose models are in (scene units); `None` until one is.
    fn ship_bounds(&self, e: &mut Editor, units: f32) -> Option<(Float3, Float3)> {
        let model = self.ship.model.as_ref()?;
        let r = e.renderer()?;
        let mut lo = Float3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = Float3::new(f32::MIN, f32::MIN, f32::MIN);
        let place = scaling(1.0 / units);

        // Sails alone span what they do themselves; else the masts do.
        let sails_alone = !model.parts.iter().any(|p| p.what.solid || p.what.skinned);
        for p in model.parts.iter().filter(|p| p.what.solid || p.what.skinned || (sails_alone && p.what.cloth)) {
            let key = if p.what.solid { p.model.clone() } else { format!("{}{MODEL_SKINNED_SUFFIX}", p.model) };
            match r.models().state(&key) {
                State::Ready => {}
                State::Failed => continue,
                _ => return None,
            }

            let Some(m) = r.models().model(&key) else { continue };
            let world = place * p.local;
            for k in 0..8 {
                let c = Float3::new(
                    if k & 1 != 0 { m.bmax.x } else { m.bmin.x },
                    if k & 2 != 0 { m.bmax.y } else { m.bmin.y },
                    if k & 4 != 0 { m.bmax.z } else { m.bmin.z },
                );
                let q = world.transform_point(c);
                lo = Float3::new(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
                hi = Float3::new(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
            }
        }

        (lo.x <= hi.x).then_some((lo, hi))
    }

    /// What the parts of a node span, as drawn (scene units).
    pub(super) fn ship_node_span(&mut self, e: &Editor, node: &NodePath) -> Option<(Float3, Float3)> {
        let parts = &self.ship.model.as_ref()?.parts;
        let of_node: Vec<usize> = (0..parts.len()).filter(|&k| parts[k].node.as_ref().is_some_and(|n| n.starts_with(node))).collect();
        let mut span: Option<(Float3, Float3)> = None;
        let place = self.ship_place(e);
        for k in of_node {
            for p in self.ship_triangles(e, k, &place).into_iter().flatten() {
                let (lo, hi) = span.unwrap_or((p, p));
                span = Some((
                    Float3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
                    Float3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
                ));
            }
        }

        span
    }

    fn ship_radius(&self, e: &mut Editor, units: f32) -> Option<f32> {
        self.ship_bounds(e, units).map(|(lo, hi)| {
            let d = hi - lo;
            (d.x * d.x + d.y * d.y + d.z * d.z).sqrt() * 0.5
        })
    }

    /// The naval unit whose logic adds oars and weapons: another one, or none.
    pub(super) fn set_ship_unit(&mut self, e: &mut Editor, unit: Option<String>) {
        self.clear_ship(e);
        self.ship.unit = unit;
        self.ship.guessed = false;
        self.ship.span = None;
        self.ship.framed = false;
    }

    /// For the scripts: whether framed, the parts and those whose models aren't in.
    pub(super) fn ship_state(&self, e: &mut Editor) -> String {
        let mut waiting = vec![];
        if let (Some(r), Some(m)) = (e.renderer(), &self.ship.model) {
            for p in m.parts.iter().filter(|p| p.what.solid) {
                let state = r.models().state(&p.model);
                if state != State::Ready {
                    waiting.push(format!("{}:{state:?}", super::file_name(&p.model)));
                }
            }
        }

        // How far the waves lift it (m) and tilt it (degrees), and the sails with cloth, each at its node.
        let place = self.ship_place(e);
        let units = e.scene.game_units.max(1e-3);
        let up = Float3::new(place.m[0][1], place.m[1][1], place.m[2][1]) * units;
        let sails: Vec<String> = self
            .ship
            .sails
            .iter()
            .enumerate()
            .filter_map(|(k, s)| Some((s.as_ref()?, self.ship.model.as_ref()?.parts.get(k)?.node.as_ref()?)))
            .map(|(s, node)| {
                format!("{}@{}", super::file_name(&s.model), node.iter().map(ToString::to_string).collect::<Vec<_>>().join("/"))
            })
            .collect();
        format!(
            "lift {:.2} tilt {:.1} sails {sails:?} span {:?} framed {} parts {} not ready {waiting:?}",
            place.m[1][3] * units,
            up.y.clamp(-1.0, 1.0).acos().to_degrees(),
            self.ship.span,
            self.ship.framed,
            self.ship.model.as_ref().map_or(0, |m| m.parts.len())
        )
    }

    /// The node of the part under a pixel: the nearest of the parts' triangles (the renderer doesn't pick sails or skinned parts); the
    /// renderer's hit when none is (a model not read here).
    pub(super) fn ship_pick(&mut self, e: &Editor, x: i32, y: i32, hit: SourceRef) -> Option<NodePath> {
        let count = self.ship.model.as_ref().map_or(0, |m| m.parts.len());
        let mut best: Option<(f32, usize)> = None;
        let place = self.ship_place(e);
        if let Some((origin, dir)) = e.viewport.ray(x, y) {
            for k in 0..count {
                for t in self.ship_triangles(e, k, &place) {
                    if let Some(d) = ray_triangle(origin, dir, &t)
                        && best.is_none_or(|(b, _)| d < b)
                    {
                        best = Some((d, k));
                    }
                }
            }
        }

        match best {
            Some((_, k)) => self.ship.model.as_ref()?.parts.get(k)?.node.clone(),
            None => (hit.doc == self.doc).then(|| self.ship_node_of(hit.item)).flatten(),
        }
    }

    /// What a picture of parts of a ship shows (the thumbnails, in ship mode).
    pub(super) fn ship_picture(&mut self, e: &Editor, parts: &[AssembledPart], colours: [[f32; 3]; 4]) -> Shown {
        let Some(vfs) = e.vfs().cloned() else { return (vec![], None) };
        let rest = self.ship.rest.get_or_insert_with(at_rest).clone();
        let units = e.scene.game_units.max(1e-3);
        picture(&|p| vfs.read(p).ok(), &mut |m| self.geometry_of(e, m), units, parts, &rest, colours)
    }

    /// The model of a ship's part of a node, for the status line.
    pub(super) fn ship_part_name(&self, path: &NodePath) -> String {
        self.ship
            .model
            .as_ref()
            .and_then(|m| m.parts.iter().find(|p| p.node.as_ref() == Some(path)))
            .map(|p| super::file_name(&p.model).to_owned())
            .unwrap_or_default()
    }
}

/// The palette of a ship's skinned parts at rest.
pub(super) fn at_rest() -> Arc<Vec<[f32; 12]>> {
    Arc::new(vec![SKINNED_NO_OFFSET; SAIL_BONES])
}

/// Parts of a ship, each as the ship draws it, at rest, and their bounds (scene units).
pub(super) fn picture(
    read: &Reader,
    geometry: &mut dyn FnMut(&str) -> Option<Arc<PartGeometry>>,
    units: f32,
    parts: &[AssembledPart],
    rest: &Arc<Vec<[f32; 12]>>,
    colours: [[f32; 3]; 4],
) -> Shown {
    let world = scaling(1.0 / units);
    let mut out = vec![];
    let mut span = Span::default();
    for a in parts {
        let p = ShipPart {
            model: a.model.clone(),
            node: None,
            local: Float4x4::IDENTITY,
            masks: a.masks,
            decal_diffuse: a.decal_diffuse.clone(),
            decal_normal: a.decal_normal.clone(),
            tint: a.tint,
            what: part_meshes(read, &a.model),
            row: None,
            row_offset: 0.0,
            cloth: None,
        };
        span.add(geometry(&p.model).as_deref(), &ShipModel::rest_part(&p), &world, rest, rest);
        out.extend(payloads(&p, rest, colours, None).into_iter().map(|(_, payload)| (world, payload)));
    }

    (out, span.bounds())
}

/// A sail model's ropes as its cloth has them.
fn ropes_of(p: &ShipPart, cloth: &ClothSim) -> Ropes {
    let [diffuse, normal] = p.cloth.as_ref().map(|rig| rig.rope_textures.clone()).unwrap_or_default();
    Ropes { lines: cloth.ropes().into_iter().map(|(nodes, v, radius)| RopeLine { nodes, v, radius }).collect(), diffuse, normal }
}

/// What a ship part puts in the scene: its solid meshes, its ropes and its sails, as their cloth has them or at rest.
fn payloads(p: &ShipPart, rest: &Arc<Vec<[f32; 12]>>, colours: [[f32; 3]; 4], sail: Option<&Sail>) -> Vec<(Moves, Payload)> {
    let mut out = vec![];
    if p.what.solid {
        out.push((Moves::Whole, Payload::MeshInstance(MeshInstance { model: p.model.clone(), lod: true, ..MeshInstance::default() })));
    }

    // The ropes read POSITION4.w as their burn.
    if let Some(s) = sail {
        out.push((Moves::Ropes, Payload::Ropes(ropes_of(p, &s.cloth))));
    } else if p.what.ropes {
        let model = format!("{}{MODEL_ROPES_SUFFIX}", p.model);
        out.push((Moves::Whole, Payload::MeshInstance(MeshInstance { model, lod: false, p4: [0.0; 4], ..MeshInstance::default() })));
    }

    if p.what.skinned {
        out.push((
            Moves::Whole,
            Payload::SkinnedInstance(SkinnedInstance {
                parts: Arc::new(vec![ShipModel::rest_part(p)]),
                palette: rest.clone(),
                bones: rest.clone(),
                casts_shadow: true,
                faction_colours: colours,
                wounds: Default::default(),
            }),
        ));
    }

    if p.what.cloth {
        let part = SkinnedPart {
            model: p.model.clone(),
            tint: [0.0; 4],
            dirt_offset: [0.0; 2],
            decal_diffuse: None,
            decal_normal: None,
            masks: p.masks,
            bone: None,
            offset: SKINNED_NO_OFFSET,
        };
        out.push((
            Moves::Sail,
            Payload::SkinnedInstance(SkinnedInstance {
                parts: Arc::new(vec![part]),
                palette: sail.map_or_else(|| rest.clone(), |s| s.palette.clone()),
                bones: rest.clone(),
                casts_shadow: true,
                faction_colours: colours,
                wounds: Default::default(),
            }),
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_wind_is_a_ship_of_another_heading() {
        let level = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let wind = |from: f32| ship_wind(turned_to_wind(level, from)).map(|v| (v * 10.0).round() / 10.0);
        let game = ship_wind(level).map(|v| (v * 10.0).round() / 10.0);
        assert_eq!(wind(WIND_FROM), game, "from astern, the game's");
        assert_eq!((wind(0.0)[0], wind(0.0)[2]), (0.0, 1.0), "against the bow: the least the game has");
        assert_eq!((wind(270.0)[0], wind(90.0)[0]), (5.0, -5.0), "from -X it blows to +X, held to the game's share of the way ahead");
    }
}
