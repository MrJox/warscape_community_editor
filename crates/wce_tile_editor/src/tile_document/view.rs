//! What a tile document shows: the terrain (and its ground look), the building models, the markers, polygon outlines, water, tile links and the
//! highlight overlay, and the descriptions of its items.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;
use wce_formats::c_num::strtod;
use wce_foundation::math::{Double3, Float3, Float4x4, dot, translation};
use wce_foundation::{log, wce_prof};
use wce_scene::render_scene::{
    Decal, EntityId, LayerId, LfMap, MeshInstance, Overlay, OverlayVertex, Payload, PointLight, RenderScene, SourceRef, Terrain,
    TerrainImage, TerrainMaterial, TerrainSkin, VfxEmitter, Water, WaterVertex, overlay_colour, overlay_slot,
};
use wce_tile::blend_field::BlendField;
use wce_tile::ground_type_field::GroundTypeField;
use wce_tile::height_field::HeightField;
use wce_tile::ted_scene::parse_vec3;
use wce_tile::world_transform::{WorldTransform, euler_matrix, world_transform};

use super::areas::{EDGE_HALF, EdgeColours, edge_strip};
use super::context::template::{Mask, RING_DROP};
use super::index::{matrix_of, polygon_colour, style_of};
use super::{
    GroundInfo, LinkCell, MATERIAL_IDS, NORMAL_IDS, PieceProps, SKIN_IDS, TERRAIN, Tile, elem_of, item_of, next_id, piece_of, scene_key,
};
use crate::terrain_bake::{
    BakeRequest, TerrainLook, TerrainView, bake_terrain_colour, bake_terrain_map_view, ground_types_report, ground_types_set,
};
use crate::terrain_material::{MaterialRequest, build_terrain_material, patch_blend_maps, patch_terrain_normal, terrain_normal_image};

/// What a river of the editor's carries in its vertices' last value, plus its foam (`wce_tile_io::attila::river::MARKED_FOAM_BASE`, the
/// same number: the export's and the editor's water alike).
const MARKED_FOAM_BASE: f64 = 2.0;

/// A river's water at a place along it (world metres): its surface's height, its width, and how it is drawn there.
pub(super) struct RiverSample {
    pub(super) x: f64,
    pub(super) z: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    flow: f64,
    foam: f64,
    alpha: f64,

    /// A river the editor's river shader draws (`river_files::SHADER_RIVER_ATTRS`): its vertices carry its foam as an export's do
    /// (`wce_tile_io::attila::river::MARKED_FOAM_BASE`), which the editor's river shader reads.
    marked: bool,
}

#[derive(Clone, Copy)]
pub(super) struct RiverPoint {
    /// World metres; y = the spline's own height.
    x: f64,
    z: f64,
    y: f64,

    width: f64,
    foam: f64,
    fade: f64,
    flow: f64,

    /// Control handles as world positions (x, z metres, y local metres).
    cin: [f64; 3],
    cout: [f64; 3],

    /// Its waterfall's drop (metres; 0: none; `wce_tile::river_files::FALLS_ATTR`).
    pub(super) falls: f64,
}

/// A river's points from BOB's `river_spline<n>.xml` (game units across; a `SPLINE` per segment, POINT0 .. POINT3 the point, its
/// controlOut, the next point's controlIn and the next point; width, foam and flow the segment's start point's on all four, alpha_fade
/// the point's own on POINT0 and POINT3), heights / `up` from the file's (its heights are the scene's / `height`). `None` when it has no
/// segment.
fn file_river_points(text: &[u8], height: f64, up: f64) -> Option<Vec<RiverPoint>> {
    let doc = wce_formats::XmlDoc::parse(text.to_vec()).ok()?;
    let els = doc.elements();
    let num = |e: usize, n: &str| doc.get(e, n).and_then(|v| strtod(&v)).unwrap_or(0.0);
    let at = |e: usize| [num(e, "x"), num(e, "y") * height / up, num(e, "z")];
    let mut pts: Vec<RiverPoint> = vec![];
    for s in (0..els.len()).filter(|&i| els[i].name == "SPLINE") {
        let corner = |k: usize| els[s].children.iter().copied().find(|&c| els[c].name == format!("POINT{k}"));
        let (Some(p0), Some(p1), Some(p2), Some(p3)) = (corner(0), corner(1), corner(2), corner(3)) else { continue };
        let (width, foam, flow) = (num(p0, "width"), num(p0, "foam_amount"), num(p0, "flow_speed"));
        match pts.last_mut() {
            Some(last) => (last.cout, last.width, last.foam, last.flow) = (at(p1), width, foam, flow),
            None => {
                let [x, y, z] = at(p0);
                pts.push(RiverPoint { x, y, z, width, foam, fade: num(p0, "alpha_fade"), flow, cin: at(p0), cout: at(p1), falls: 0.0 });
            }
        }

        let [x, y, z] = at(p3);
        pts.push(RiverPoint { x, y, z, width, foam, fade: num(p3, "alpha_fade"), flow, cin: at(p2), cout: at(p3), falls: 0.0 });
    }

    (pts.len() >= 2).then_some(pts)
}

/// A piece's own transform inside its building: the position (scene units), the euler angles (radians) and the scale.
pub(crate) fn piece_local(p: &PieceProps) -> Float4x4 {
    let w = WorldTransform {
        position: Double3::new(f64::from(p.position[0]), f64::from(p.position[1]), f64::from(p.position[2])),
        rotation: euler_matrix(Double3::new(f64::from(p.euler[0]), f64::from(p.euler[1]), f64::from(p.euler[2]))),
    };
    matrix_of(&w, 1.0, Some(Double3::new(f64::from(p.scale[0]), f64::from(p.scale[1]), f64::from(p.scale[2]))))
}

/// The model of a piece at a destruction level of a building that has `levels`: the highest level is the intact piece (`..._destruct01`, what the
/// tile draws), each lower one the next more damaged file (`..._destruct02` ...), level 0 the last.
/// The piece file of a destruction level: 0 is the intact `destruct01` (the vanilla tiles store 0 on almost every building), level `n` is
/// `destruct{n + 1}`, up to the building's last level.
pub(crate) fn piece_model(base: &str, level: i64, levels: u32) -> String {
    let top = i64::from(levels.max(1)) - 1;
    if level <= 0 || !base.contains("destruct01") {
        return base.to_owned();
    }

    base.replacen("destruct01", &format!("destruct{:02}", level.min(top) + 1), 1)
}

fn bits_equal(a: &[OverlayVertex], b: &[OverlayVertex]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.rgba == y.rgba
                && x.p.x.to_bits() == y.p.x.to_bits()
                && x.p.y.to_bits() == y.p.y.to_bits()
                && x.p.z.to_bits() == y.p.z.to_bits()
        })
}

fn link_colour(set: &str, alpha: f32) -> u32 {
    let [r, g, b] = link_rgb(set);
    overlay_colour(r, g, b, alpha)
}

/// A link set's colour, on the ground and on the Tile panel's map of the links.
pub fn link_rgb(set: &str) -> [f32; 3] {
    const TABLE: [(&str, f32, f32, f32); 8] = [
        ("sea", 0.15, 0.35, 0.95),
        ("river", 0.1, 0.85, 0.95),
        ("roads", 0.9, 0.75, 0.35),
        ("sea_coast", 0.95, 0.9, 0.2),
        ("roads_stone", 0.7, 0.7, 0.75),
        ("roads_mountain", 0.6, 0.4, 0.2),
        ("river_shallow", 0.5, 0.95, 0.8),
        ("cliff_custom", 0.95, 0.35, 0.2),
    ];

    if let Some(&(_, r, g, b)) = TABLE.iter().find(|c| c.0 == set) {
        return [r, g, b];
    }

    let h = set.bytes().fold(2_166_136_261u32, |h, c| (h ^ u32::from(c)).wrapping_mul(16_777_619));
    [0.35 + (h & 255) as f32 / 400.0, 0.35 + ((h >> 8) & 255) as f32 / 400.0, 0.35 + ((h >> 16) & 255) as f32 / 400.0]
}

/// Cuts a material's blend / index maps down to a rectangle inside the one they cover (whole pixels; the rectangle follows them).
pub(crate) fn crop_material(m: &mut TerrainMaterial, x0: f64, z0: f64, x1: f64, z1: f64) {
    let (w, h) = (m.blend.w, m.blend.h);
    if w == 0 || h == 0 || m.x1 <= m.x0 || m.z1 <= m.z0 {
        return;
    }

    let (ppx, ppz) = (f64::from(w) / (m.x1 - m.x0), f64::from(h) / (m.z1 - m.z0));
    let (i0, j0) =
        (((x0 - m.x0) * ppx).round().clamp(0.0, f64::from(w - 1)) as u32, ((z0 - m.z0) * ppz).round().clamp(0.0, f64::from(h - 1)) as u32);
    let (i1, j1) = (
        ((x1 - m.x0) * ppx).round().clamp(f64::from(i0 + 1), f64::from(w)) as u32,
        ((z1 - m.z0) * ppz).round().clamp(f64::from(j0 + 1), f64::from(h)) as u32,
    );
    let crop = |img: &TerrainImage| -> TerrainImage {
        let Some(px) = &img.rgba else { return img.clone() };
        if img.w != w || img.h != h {
            return img.clone();
        }

        let mut out = Vec::with_capacity(((i1 - i0) * (j1 - j0) * 4) as usize);
        for j in j0..j1 {
            let row = (j * w) as usize * 4;
            out.extend_from_slice(&px[row + i0 as usize * 4..row + i1 as usize * 4]);
        }

        TerrainImage { w: i1 - i0, h: j1 - j0, rgba: Some(Arc::new(out)) }
    };

    m.blend = crop(&m.blend);
    m.index = crop(&m.index);
    let (nx0, nz0) = (m.x0 + f64::from(i0) / ppx, m.z0 + f64::from(j0) / ppz);
    let (nx1, nz1) = (m.x0 + f64::from(i1) / ppx, m.z0 + f64::from(j1) / ppz);
    (m.x0, m.z0, m.x1, m.z1) = (nx0, nz0, nx1, nz1);
}

fn empty_overlay() -> Payload {
    Payload::Overlay(Overlay { pickable: false, ..Default::default() })
}

/// A type's marker batch before its markers are drawn: with a buffer of its own from the start (`rebuild_batch`), so that its first
/// markers do not make the renderer collect every overlay again.
fn empty_marker_batch() -> Payload {
    Payload::Overlay(Overlay { pickable: false, own_buffer: true, ..Default::default() })
}

/// The folder of a decompiled project its tile's packed terrain is carried in (`wce_tile_io::attila::stage_b::CARRIED_DIR`).
pub(super) const TERRAIN_CARRIED_DIR: &str = "decompiled_terrain";

impl Tile {
    pub(crate) fn source(&self, item: u64) -> SourceRef {
        SourceRef { doc: self.id, item }
    }

    // ---- ground look

    /// The ground's look: a view setting, not an edit (not on the undo stack and not saved).
    /// Draws the terrain over the tile's own cells only (the map context draws its neighbours where the border was), or all of it again.
    pub fn set_clip_to_tile(&mut self, scene: &mut RenderScene, on: bool) {
        if self.clip_to_tile == on {
            return;
        }

        self.clip_to_tile = on;

        // The tile's own sea gives way to the map context's.
        self.water_dirty = true;
        if self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
            self.update_terrain(scene, false);
        }
    }

    /// The tile's ground material (its whole blend map), if it has one: the map context makes its plain ground from it.
    pub fn ground_material_base(&self) -> Option<Arc<TerrainMaterial>> {
        self.material_base.clone()
    }

    /// The map context's LF map under the tile (its ground is drawn on it as the game does, relative to the median LF under it, and its
    /// objects with `lift_objects`), or none.
    pub fn set_context_lf(&mut self, scene: &mut RenderScene, lf: Option<Arc<LfMap>>, lift_objects: bool) {
        if self.context_lf.as_ref().map(|l| l.id) == lf.as_ref().map(|l| l.id) {
            return;
        }

        let lifts = lift_objects || self.context_lifts;
        self.context_lf = lf;
        self.context_lifts = lift_objects;
        if self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
            self.update_terrain(scene, false);
            if lifts {
                self.publish_items(scene, self.layer, true);
            }
        }
    }

    pub fn terrain_look(&self) -> &TerrainLook {
        &self.look
    }

    /// A small picture of a ground texture group, in the look's climate and season: the middle of its first texture, `size` pixels of a mip
    /// a few times larger. The whole texture that small is a flat colour; a piece of it shows the grain.
    pub fn ground_thumbnail(&self, group: &str, size: u32) -> Option<wce_formats::dds_decode::Rgba8Image> {
        self.ground_variation_thumbnail(group, 0, size)
    }

    /// [`Self::ground_thumbnail`] of one of the group's four textures (0..3); a Three Kingdoms tile's are single ones.
    pub fn ground_variation_thumbnail(&self, group: &str, variation: u8, size: u32) -> Option<wce_formats::dds_decode::Rgba8Image> {
        let files = self.files.as_deref()?;
        let path = if crate::tk_ground::is_three_kingdoms(&self.project.dir) {
            crate::tk_ground::picture(&self.project.dir, &self.look, group, files)?
        } else {
            let climates = self.climates();
            let climate = climates.find(&self.look.climate).or_else(|| climates.find("default"));
            let folder = climate.map_or_else(|| climates.default_folder(), |c| climates.folder_of(c));
            let group = climates.group_of(climate, group);
            climates.texture_path(&folder, group, i32::from(variation.min(3)), &self.look.season, false, |p| files.exists(p))?
        };
        let bytes = files.read(&path).ok()?;
        let info = wce_formats::dds_decode::dds_info(&bytes);
        let mip = (info.width.max(info.height) / (size.max(1) * 3)).checked_ilog2().unwrap_or(0);
        let image = wce_formats::dds_decode::dds_decode_mip(&bytes, mip).ok()?;
        let (w, h) = (size.min(image.w), size.min(image.h));
        let (x0, y0) = ((image.w - w) / 2, (image.h - h) / 2);
        let px = (0..h).flat_map(|y| (0..w).flat_map(move |x| [x0 + x, y0 + y])).collect::<Vec<_>>();
        let px = px.as_chunks::<2>().0.iter().flat_map(|p| image.at(p[0], p[1]).iter().copied()).collect();
        Some(wce_formats::dds_decode::Rgba8Image { w, h, px })
    }

    /// The water depth view's raster (the tool works it out from stage B's water map); the view is drawn again when it shows.
    pub fn set_water_depth(&mut self, scene: &mut RenderScene, depth: Option<crate::terrain_bake::WaterDepth>) {
        self.water_depth = depth.map(Arc::new);
        if self.look.view == TerrainView::WaterDepth {
            self.skin = None;
            if self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
                self.update_terrain(scene, false);
            }
        }
    }

    pub fn water_depth(&self) -> Option<&crate::terrain_bake::WaterDepth> {
        self.water_depth.as_deref()
    }

    pub fn set_terrain_look(&mut self, scene: &mut RenderScene, look: TerrainLook) {
        if look == self.look {
            return;
        }

        let season_changed = look.season != self.look.season;
        self.look = look;
        if self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
            self.update_terrain(scene, false);
        }

        // The placed effects play in their seasons only: they start or stop.
        if season_changed && self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
            for e in self.instances.clone() {
                self.refresh_payload(scene, e);
            }
        }
    }

    /// Whether a VFXInstance plays in the terrain look's season (`seasons`, all when missing).
    fn in_season(&self, elem: usize) -> bool {
        let Some(text) = self.tscene().get(elem, "seasons") else { return true };
        let on = wce_tile::properties::parse_seasons(&text);
        match self.look.season.as_str() {
            "wi" => on[0],
            "sp" => on[1],
            "au" => on[3],
            _ => on[2],
        }
    }

    /// What the colour is, or why it is the plain texture.
    pub fn terrain_note(&self) -> &str {
        &self.terrain_note
    }

    /// The debug view's image (blend groups, ground types, protection).
    pub fn baked_colour(&self) -> Option<&crate::terrain_bake::BakedColour> {
        self.skin_baked.as_deref()
    }

    pub fn ground_info(&self) -> &GroundInfo {
        &self.ground_info
    }

    /// The bake / material area: the bordered tile.
    fn blend_area(&self) -> (f64, f64, f64, f64) {
        let b = if self.project.bordered() || self.bordered_blend_map() { 128.0 } else { self.project.border_m() };
        (-b, -b, self.extent_x() + b, self.extent_z() + b)
    }

    /// The tile has a material area: an entry, heights, and a height map with its border or a blend map with one (a tile built without
    /// the height map's border, `overlap_border_size` 0: TDD's `middle_men_city_esgaroth/minor` decompiled from the packs has a 1024 x 1024
    /// height map and a 1280 x 1280 blend map; without a material it had none, and in a map context one such tile turned all the ground off).
    fn has_blend_area(&self) -> bool {
        self.project.has_height() && self.project.has_entry() && (self.project.bordered() || self.bordered_blend_map())
    }

    /// Whether the tile's blend_map.tif covers it with a one-cell border, by its size alone (TEd's layout: a 242-byte header, then 16
    /// 16-bit weights a pixel; a bordered map is (cells + 2) * k pixels a side): the file is not read.
    fn bordered_blend_map(&self) -> bool {
        let info = &self.project.info;
        let (cx, cy) = (u64::from(info.cells_x), u64::from(info.cells_y));
        let Ok(md) = std::fs::metadata(self.project.dir.join("blend_map.tif")) else { return false };
        let px = md.len().saturating_sub(242);
        if cx == 0 || cy == 0 || px % 32 != 0 || (px / 32) % ((cx + 2) * (cy + 2)) != 0 {
            return false;
        }

        let k2 = px / 32 / ((cx + 2) * (cy + 2));
        let k = k2.isqrt();
        k > 0 && k * k == k2
    }

    /// The skin of the terrain payload for the current look: baked once per (climate, season) and kept until the look changes. The debug views
    /// of the tile's maps (TEd's blend groups, ground types, protection) are images over the ground; the game-look colour is the material.
    fn ground_skin(&mut self) -> Option<Arc<TerrainSkin>> {
        if !self.look.blended {
            self.terrain_note = "plain tiled texture (blend off)".to_owned();
            return None;
        }

        // The material's business (ground_material); no CPU stand-in for the game's blend.
        if self.look.view == TerrainView::Colour {
            return None;
        }

        // Painted since the view was baked: the ground types at every step of a stroke, the blend groups (a whole bake) when it ends.
        let changed = match self.look.view {
            TerrainView::GroundTypes | TerrainView::WaterDepth => self.project.ground.as_mut().and_then(GroundTypeField::take_changed),
            TerrainView::BlendGroups if !self.stroke_open => self.project.blend.as_mut().and_then(BlendField::take_changed),
            _ => None,
        };

        if self.skin.is_some() && self.skin_look == self.look && changed.is_none() {
            return self.skin.clone();
        }

        // A dab of a ground types stroke: its rectangle of the map written into the view's image (the map's own pixels, its size and place)
        // instead of the whole map baked again, and the renderer told where (it cuts only the patches' pieces there again). The scene's
        // terrain let go of the skin (`update_terrain`): written in place, not copied.
        if let Some(rect) = changed.filter(|_| self.look.view == TerrainView::GroundTypes && self.skin_look == self.look)
            && let (Some(skin), Some(baked), Some(ground)) = (self.skin.as_mut(), self.skin_baked.as_mut(), self.project.ground.as_ref())
            && (skin.w, skin.h) == (ground.width(), ground.height())
            && (baked.w, baked.h) == (skin.w, skin.h)
        {
            wce_prof!("tile.ground_types_patch");
            let (s, b) = (Arc::make_mut(skin), Arc::make_mut(baked));
            let before = ground_types_set(&s.rgba, s.w, rect);
            ground.rgba_into(&mut s.rgba, rect);
            ground.rgba_into(&mut b.rgba, rect);
            b.set = b.set + ground_types_set(&s.rgba, s.w, rect) - before;
            b.report = ground_types_report(b.set);
            self.terrain_note = format!("debug view, {}", b.report);
            let from = s.id;
            self.skin_id = next_id(&SKIN_IDS);
            (s.id, s.dirty) = (self.skin_id, Some((from, [rect.0, rect.1, rect.2, rect.3])));
            return self.skin.clone();
        }

        self.skin = None;
        self.skin_baked = None;
        self.skin_look = self.look.clone();
        if !self.has_blend_area() {
            self.terrain_note = "plain tiled texture (the tile has no database entry or no height map: no blend map area)".to_owned();
            return None;
        }

        let p = &self.project;
        let (x0, z0, x1, z1) = self.blend_area();
        let rq = BakeRequest {
            blend_map: p.dir.join("blend_map.tif"),
            folder: p.dir.clone(),
            groups: p.entry.as_ref().expect("an entry").texture_group(),
            x0,
            z0,
            w_m: x1 - x0,
            h_m: z1 - z0,
            look: self.look.clone(),
            ..Default::default()
        };

        let Some(files) = self.files.clone() else {
            self.terrain_note = "plain tiled texture (no game files)".to_owned();
            return None;
        };

        // The maps in memory when read (painted), else their files.
        if matches!(self.look.view, TerrainView::GroundTypes | TerrainView::WaterDepth) {
            let _ = self.project.load_ground();
        }

        if self.look.view == TerrainView::WaterDepth {
            let Some(water) = self.water_depth.clone() else {
                self.terrain_note = "water depth: being worked out (stage B's water map)".to_owned();
                self.skin_look = TerrainLook::default();
                return None;
            };

            let baked = Arc::new(crate::terrain_bake::bake_water_depth(&rq, &water, self.project.ground.as_ref()));
            let k = self.project.mpp_z() / self.project.mpp_x();
            self.skin_id = next_id(&SKIN_IDS);
            let skin = Arc::new(TerrainSkin {
                x0: baked.x0,
                z0: baked.z0 / k,
                w_m: baked.w_m,
                h_m: baked.h_m / k,
                w: baked.w,
                h: baked.h,
                rgba: baked.rgba.clone(),
                id: self.skin_id,
                dirty: None,
            });
            self.skin = Some(skin.clone());
            self.terrain_note = format!("debug view, {}", baked.report);
            self.skin_baked = Some(baked);
            return Some(skin);
        }

        let map_view = matches!(self.look.view, TerrainView::GroundTypes | TerrainView::Protection);
        let baked = if map_view {
            bake_terrain_map_view(&rq, self.project.ground.as_ref())
        } else {
            bake_terrain_colour(&rq, self.project.blend.as_ref(), self.climates(), files.as_ref())
        };
        let baked = match baked {
            Ok(b) => Arc::new(b),
            Err(why) => {
                self.terrain_note = format!("plain tiled texture: {why}");
                log::info(format!("terrain: {}", self.terrain_note));
                return None;
            }
        };

        // The terrain entity's z axis is scaled by k (rows of the height map vs columns): the skin is in the terrain's own coordinates.
        let k = self.project.mpp_z() / self.project.mpp_x();
        self.skin_id = next_id(&SKIN_IDS);
        let skin = Arc::new(TerrainSkin {
            x0: baked.x0,
            z0: baked.z0 / k,
            w_m: baked.w_m,
            h_m: baked.h_m / k,
            w: baked.w,
            h: baked.h,
            rgba: baked.rgba.clone(),
            id: self.skin_id,
            dirty: None,
        });

        self.skin = Some(skin.clone());
        self.terrain_note =
            format!("{}{}", if self.look.view == TerrainView::Colour { "blended ground: " } else { "debug view, " }, baked.report);
        self.skin_baked = Some(baked);
        log::info(format!("terrain: {}", self.terrain_note));
        Some(skin)
    }

    /// The ground for the game's terrain shaders: the blend / index maps and the climate's texture list are made once per look, the normal map
    /// from the current heights every time (a stroke changes it).
    fn ground_material(&mut self, t: &Terrain, same_heights: bool) -> Option<Arc<TerrainMaterial>> {
        self.ground_info = GroundInfo::default();
        if !self.look.blended || self.look.view != TerrainView::Colour {
            self.material_base = None;
            return None;
        }

        if self.material_base.is_none() || self.material_look != self.look {
            self.material_base = None;
            self.material_clip_id = 0;
            self.clip_alpha = None;
            self.material_look = self.look.clone();
            if !self.has_blend_area() {
                self.terrain_note = "plain tiled texture (the tile has no database entry or no height map: no blend map area)".to_owned();
                return None;
            }

            let Some(files) = self.files.clone() else {
                self.terrain_note = "plain tiled texture (no game files)".to_owned();
                return None;
            };

            // Three Kingdoms: blend0 / blend1 and the variation's eight textures, no blend_map.tif (crate::tk_ground).
            let three_kingdoms = crate::tk_ground::is_three_kingdoms(&self.project.dir);
            if !three_kingdoms && let Err(why) = self.project.load_blend() {
                self.terrain_note = format!("plain tiled texture: {why}");
                return None;
            }

            let p = &self.project;
            let h = p.height.as_ref().expect("a height map");
            let (x0, z0, x1, z1) = self.blend_area();
            self.material_id = next_id(&MATERIAL_IDS);
            let rq = MaterialRequest {
                folder: p.dir.clone(),
                groups: p.entry.as_ref().expect("an entry").texture_group(),
                x0,
                z0,
                x1,
                z1,
                y0: h.min_height() / p.unit_scale,
                y1: (h.min_height() + h.scale()) / p.unit_scale,
                look: self.look.clone(),
                id: self.material_id,
            };

            let built = match p.blend.as_ref() {
                // read from the files: what is painted and not saved goes over them
                painted if three_kingdoms => crate::tk_ground::material(&rq, files.as_ref()).map(|(mut m, report)| {
                    if let Some(b) = painted {
                        patch_blend_maps(&mut m, b, (0, 0, b.width(), b.height()));
                    }

                    (m, report)
                }),
                Some(blend) => build_terrain_material(&rq, blend, self.climates(), files.as_ref()),
                None => Err("no blend map".to_owned()),
            };
            if let Some(b) = self.project.blend.as_mut() {
                b.take_changed();
            }

            match built {
                Ok((m, report)) => {
                    self.terrain_note = format!("blended ground: {report}");
                    log::info(format!("terrain: {}", self.terrain_note));
                    let climate = self.climates().find(&self.look.climate).map_or_else(|| "default".to_owned(), |c| c.name.clone());
                    let layers = m.diffuse.iter().filter(|d| !d.is_empty()).count() as i32;
                    self.ground_info_base = GroundInfo { game_shaders: true, layers, climate, season: self.look.season.clone() };
                    self.material_base = Some(Arc::new(m));
                }

                Err(why) => {
                    self.terrain_note = format!("plain tiled texture: {why}");
                    log::info(format!("terrain: {}", self.terrain_note));
                    return None;
                }
            }
        }

        // Painted since: the maps again over what changed, and what changed for the renderer (it writes that part of its maps).
        if let Some(b) = self.project.blend.as_mut()
            && let Some(rect) = b.take_changed()
            && let Some(base) = self.material_base.as_mut()
        {
            let m = Arc::make_mut(base);
            patch_blend_maps(m, self.project.blend.as_ref().expect("taken above"), rect);
            let from = m.blend_id;
            m.blend_id = next_id(&NORMAL_IDS);
            m.blend_dirty = Some((from, [rect.0, rect.1, rect.2, rect.3]));
        }

        self.ground_info = self.ground_info_base.clone();
        let mut m = (**self.material_base.as_ref()?).clone();
        if self.clip_to_tile {
            // As the neighbours' (`context::template`): the material over the tile with its border, faded out past the tile's edges by
            // the game's alpha, so the open tile and its neighbours crossfade (the resolve divides by the weights' sum); cut at the edge,
            // with no alpha, the open tile's ground met the neighbours' faded one in a seam. Cut to the tile when the game has no alpha.
            if self.clip_alpha.is_none() {
                let cells = (self.project.info.cells_x.max(1), self.project.info.cells_y.max(1));
                let alpha = self
                    .files
                    .as_deref()
                    .zip(self.project.entry.as_ref())
                    .and_then(|(f, e)| super::context::template::game_alpha(e, cells, f));
                self.clip_alpha = Some(alpha);
            }

            let (b, ex, ez) = (128.0, self.extent_x(), self.extent_z());
            let bordered =
                (m.x0 + b).abs() < 1e-6 && (m.z0 + b).abs() < 1e-6 && (m.x1 - ex - b).abs() < 1e-6 && (m.z1 - ez - b).abs() < 1e-6;
            match self.clip_alpha.clone().flatten().filter(|_| bordered) {
                Some(alpha) => m.alpha = alpha,
                // Its own blend maps are drawn whole: faded out at the edges, as a neighbour's.
                None if m.three_kingdoms.is_some() => m.alpha = super::context::template::alpha_map(&m, ex, ez),
                None => crop_material(&mut m, 0.0, 0.0, ex, ez),
            }

            // Other maps: another material for the renderer (it keeps a material's maps by its id).
            if self.material_clip_id == 0 {
                self.material_clip_id = next_id(&MATERIAL_IDS);
            }

            m.id = self.material_clip_id;
        }

        // Another frame's crop: its pixels are not the base's (the renderer makes the maps again).
        if self.clip_to_tile {
            m.blend_dirty = None;
        }

        // The normal map follows the heights: the last one while they did not change, written again where a dab changed them.
        let size = (m.blend.w, m.blend.h);
        let cells = self.heights_changed.take().filter(|_| !same_heights);
        let patched = match (cells, self.normal_image.as_mut().filter(|(w, h, _)| (*w, *h) == size)) {
            (Some(cells), Some((_, _, img))) => {
                wce_prof!("tile.normal_patch");
                let k = self.project.mpp_z() / self.project.mpp_x();
                patch_terrain_normal(img, &t.heights, t.nx, t.nz, f64::from(t.step), f64::from(t.step) * k, cells)
            }

            _ => None,
        };

        if let Some(rect) = patched {
            let from = self.normal_id;
            self.normal_id = next_id(&NORMAL_IDS);
            m.normal = self.normal_image.as_ref().map(|(_, _, img)| img.clone()).unwrap_or_default();
            m.normal_dirty = Some((from, rect));
        }

        match self.normal_image.as_ref().filter(|(w, h, _)| (same_heights || patched.is_some()) && *w == m.blend.w && *h == m.blend.h) {
            Some((_, _, img)) => m.normal = img.clone(),
            None => {
                wce_prof!("tile.normal_map");
                let k = self.project.mpp_z() / self.project.mpp_x();
                // In a map context the grid is the tile's own cells, the material (with the game's alpha) the tile with its border: the
                // normals from the heights over the whole height map (the image lays the grid over the material's rectangle).
                m.normal = match self.project.height.as_ref().filter(|_| self.clip_to_tile && m.x0 < 0.0) {
                    Some(hf) => {
                        let (w, h, unit) = (hf.width(), hf.height(), self.project.unit_scale);
                        let all: Vec<f32> =
                            (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| (hf.metres(x, y) / unit) as f32).collect();
                        terrain_normal_image(&all, w as i32, h as i32, self.project.mpp_x(), self.project.mpp_z(), m.blend.w, m.blend.h)
                    }
                    None => terrain_normal_image(&t.heights, t.nx, t.nz, f64::from(t.step), f64::from(t.step) * k, m.blend.w, m.blend.h),
                };
                self.normal_id = next_id(&NORMAL_IDS);
                self.normal_image = Some((m.blend.w, m.blend.h, m.normal.clone()));
            }
        }

        m.normal_id = self.normal_id;
        self.light_edited_ground(&mut m);
        Some(Arc::new(m))
    }

    // ---- water

    pub fn water_pieces(&self) -> usize {
        self.water_entities.len()
    }

    pub fn water_note(&self) -> &str {
        &self.water_note
    }

    /// Whether this tile's rivers can have their real heights (`RIVER_HEIGHT_ATTR`): a battle tile's, whose heights were measured in game.
    pub(crate) fn rivers_keep_heights(&self) -> bool {
        !wce_tile::tile_project::is_campaign_tile(&self.project.dir)
    }

    /// What a river's scene heights are divided by in its file, which is where the game has it (`river_files::Factors`). 1 in a campaign
    /// tile, whose rivers are drawn from their files.
    pub(crate) fn river_height_factor(&self, elem: usize) -> f64 {
        if !self.rivers_keep_heights() {
            return 1.0;
        }

        self.river_factors(elem).height
    }

    /// Whether a river's points' foam_amount, flow_speed and alpha_fade can show: Rome 2's river block reads them, and the campaign
    /// map has its own river shader (its flow and fade drawn here); Attila's battle river shader reads only the position and uv
    /// (docs/re/water.md), so in an Attila battle tile they are kept as TEd stores them and change nothing.
    pub fn river_point_values_drawn(&self) -> bool {
        self.is_rome2() || wce_tile::tile_project::is_campaign_tile(&self.project.dir)
    }

    /// Whether the editor knows the pieces of the tile's game for what it lays by itself (`GameFeatures::piece_tables`): shores, lakes, a
    /// road's bridges and fences.
    pub fn lays_pieces(&self) -> bool {
        self.files.as_ref().and_then(|f| f.game()).is_none_or(|g| g.features.piece_tables)
    }

    /// Whether the tile's game is Rome 2.
    pub fn is_rome2(&self) -> bool {
        self.files.as_ref().and_then(|f| f.game()).is_some_and(|g| g.key == "rome_2")
    }

    /// What a river's point widths are multiplied by in its file, which is the width the game draws it (`river_files::Factors`: today's
    /// TEd 0.5; the kit's standard 45 m connection is a point width of 90). 1 in a campaign tile.
    pub(crate) fn river_width_factor(&self, elem: usize) -> f64 {
        if !self.rivers_keep_heights() {
            return 1.0;
        }

        self.river_factors(elem).width
    }

    fn river_factors(&self, elem: usize) -> wce_tile::river_files::Factors {
        if let Some(factors) = wce_tile::river_files::Factors::three_kingdoms_battle(&self.project.dir) {
            return factors;
        }

        let sc = self.tscene();
        let file = wce_tile::river_files::rivers(sc)
            .iter()
            .position(|&r| r == elem)
            .and_then(|n| std::fs::read(self.project.dir.join(format!("river_spline{n}.xml"))).ok());
        wce_tile::river_files::Factors::of(sc, elem, file.as_deref())
    }

    /// Each river's points and its samples along it (world metres), as its water is drawn (`rebuild_water`) and as a road crossing it finds it.
    pub(super) fn river_ribbons(&self) -> Vec<(Vec<RiverPoint>, Vec<RiverSample>)> {
        let u = self.unit();
        // Across: a campaign tile's scene is in its database's unit (0.2: BOB's river_spline<n>.xml has its x and z / 0.2, a battle tile's
        // / 2); up: the project's unit (a campaign tile's 0.2 too, `TileProject::unit_scale`). A campaign river is
        // drawn from its file when it has one (and is not edited since), as the game has it: many of the kit's campaign tile.ted rivers were edited after their file
        // was written (4x2_varient1's: 9 straight points 37 m up, its file 32 points along the carved bed, 1.48 m down), and the file's
        // width is the full width of BOB's ribbon (the packs' river block has 70 for a file's 70), TEd's times 5 or times 1 by the TEd that
        // wrote it (`river_files::Factors`). Without a file: TEd's points, the width times 5. A battle river's are TEd's, its width its
        // file's (the point's times the file's factor, 0.5 today: docs/re/water.md).
        let across = wce_tile::tile_project::height_unit(&self.project.dir);
        let campaign = wce_tile::tile_project::is_campaign_tile(&self.project.dir);
        let mut river_index = 0;
        let mut out = vec![];
        let sc = self.tscene();
        let els = sc.doc().elements();
        for e in 0..els.len() {
            // The viewed variation's rivers, counted as its file has them (a combined project's).
            if els[e].name != "SplineRiverInstance" || !sc.in_variation(e) {
                continue;
            }

            let file = self.project.dir.join(format!("river_spline{river_index}.xml"));
            let factors = (!campaign).then(|| self.river_factors(e));
            let vertical = factors.map_or(1.0, |f| f.height);
            river_index += 1;
            // Its file while the river is as it was loaded or saved (an edit is drawn from TEd's points until the save writes its file).
            // (Asked of a campaign tile alone: writing the element out again is no small thing, and this runs often.)
            let unedited = || self.project.river_texts.get(river_index - 1).is_some_and(|t| *t == sc.element_text(e));
            let text = (campaign && unedited()).then(|| std::fs::read(&file).ok()).flatten();
            let from_file =
                text.as_deref().and_then(|t| file_river_points(t, wce_tile::river_files::Factors::of(sc, e, Some(t)).height, u));
            // A battle river's ribbon is its file's width (the game's: BOB's river block has the file's widths), the point's times the
            // file's factor (today's TEd 0.5: the kit's points are 90 for the game's 45).
            let wide = factors.map_or(1.0 / across, |f| f.width);
            let w = world_transform(sc, e);
            let marked = wce_tile::river_files::SHADER_RIVER_ATTRS.iter().any(|a| sc.get(e, a).is_some());
            // Flow speeds that follow the widths, as the export writes them.
            let flows = wce_tile::river_files::width_flows(sc, e);
            let mut pts = from_file.unwrap_or_default();
            let ted = pts.is_empty();
            for &c in els[e].children.iter().filter(|&&c| ted && els[c].name == "points") {
                for &p in els[c].children.iter().filter(|&&p| els[p].name == "point") {
                    let vec = |name: &str| sc.get(p, name).and_then(|v| parse_vec3(&v, ""));
                    let Some(pos) = vec("position") else { continue };
                    let world = |q: Double3| {
                        let p = w.position + w.rotation * q;
                        [p.x / across, p.y / vertical / u, p.z / across]
                    };

                    let num = |n: &str, d: f64| sc.get(p, n).filter(|v| !v.is_empty()).map_or(d, |v| strtod(&v).unwrap_or(0.0));
                    let wp = world(pos);
                    pts.push(RiverPoint {
                        x: wp[0],
                        y: wp[1],
                        z: wp[2],
                        cin: world(vec("controlIn").unwrap_or(pos)),
                        cout: world(vec("controlOut").unwrap_or(pos)),
                        width: num("width", 1.0) * wide,
                        foam: num("foam_amount", 0.1),
                        fade: num("alpha_fade", 1.0),
                        flow: flows.as_ref().and_then(|f| f.get(pts.len()).copied()).unwrap_or_else(|| num("flow_speed", 0.5)),
                        falls: wce_tile::river_files::point_falls(sc, p),
                    });
                }
            }

            if pts.len() < 2 {
                continue;
            }

            let bez = |a: f64, b: f64, c: f64, d: f64, t: f64| {
                let s = 1.0 - t;
                s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d
            };

            // A falls: the segment after it (towards the last point, the way the water runs) starts at its foot, as the file has it;
            // the ribbon has both the lip and the foot there (two samples at one place).
            let mut samples = vec![];
            for i in 0..pts.len() - 1 {
                let (a, b) = (&pts[i], &pts[i + 1]);
                let (drop_a, drop_b) = (a.falls, 0.0);
                let chord = (b.x - a.x).hypot(b.z - a.z);
                let n = ((chord / 2.0f64.max(a.width.min(b.width) * 0.2)).ceil() as i32).clamp(2, 40);
                for k in (if i == 0 || a.falls > 0.0 { 0 } else { 1 })..=n {
                    let t = f64::from(k) / f64::from(n);
                    let x = bez(a.x, a.cout[0], b.cin[0], b.x, t);
                    let z = bez(a.z, a.cout[2], b.cin[2], b.z, t);
                    let y = bez(a.y - drop_a, a.cout[1] - drop_a, b.cin[1] - drop_b, b.y - drop_b, t);
                    samples.push(RiverSample {
                        x,
                        z,
                        y,
                        width: a.width + (b.width - a.width) * t,
                        flow: a.flow + (b.flow - a.flow) * t,
                        foam: a.foam + (b.foam - a.foam) * t,
                        alpha: a.fade + (b.fade - a.fade) * t,
                        marked,
                    });
                }
            }

            out.push((pts, samples));
        }

        out
    }

    /// Rivers: every SplineRiverInstance is a chain of Bezier segments (point i's position and controlOut, point i+1's controlIn and position,
    /// all local to the instance in scene units); the ribbon follows it with the point's width, at the height the game has it, landscape or
    /// freeform: the exported river_spline*.xml the game reads has the points' stored heights over its factor and no terrain_offset. terrain_offset is the point's height
    /// over the ground under it when TEd placed it (osgiliath minor: 23 of 26 points to the millimetre; up to 0.8 m off where the ground changed
    /// since). Adding it to the ground under every sample lifted the water of osgiliath minor's second river over the ford it starts on.
    /// The sea plane: TEd draws the sea at 0 m over every tile, whatever its tile set, as context (it is not in the file); so does this, over
    /// the bordered tile, unless the map context is shown (it draws the sea over the whole area, at 0 m relative to the open tile's place).
    /// The depth test cuts it where the ground is higher. Three Kingdoms' fields, marshes and mines lie lower than the sea, dry or with water
    /// of their own: there it is only over a tile that has it (`has_sea`).
    fn rebuild_water(&mut self, scene: &mut RenderScene, layer: LayerId) {
        for &e in &self.water_entities {
            scene.remove(e);
        }

        self.water_entities.clear();
        self.water_dirty = false;
        self.water_sea = self.has_sea();
        self.water_note.clear();
        if !self.display.show_water && !self.display.show_sea {
            self.water_note = "water hidden".to_owned();
            return;
        }

        let u = self.unit();
        let rome2 = self.is_rome2();
        let campaign = wce_tile::tile_project::is_campaign_tile(&self.project.dir);
        let (mut rivers, mut ribbons) = (0, 0);
        let mut new_water = vec![];
        let drawn = if self.display.show_water { self.river_ribbons() } else { vec![] };
        for (pts, samples) in drawn {
            rivers += 1;
            if samples.len() < 2 {
                continue;
            }

            let mut wt = Water { river: true, ..Default::default() };
            let mut foam_sum = 0.0;
            let mut cum = vec![0.0f64; samples.len()];
            for i in 1..samples.len() {
                cum[i] = cum[i - 1] + (samples[i].x - samples[i - 1].x).hypot(samples[i].z - samples[i - 1].z);
            }

            let total = *cum.last().expect("samples");
            let fade_ends = pts[0].fade > 0.01 || pts[pts.len() - 1].fade > 0.01;
            for (i, s) in samples.iter().enumerate() {
                let p0 = &samples[i.saturating_sub(1)];
                let p1 = &samples[if i + 1 < samples.len() { i + 1 } else { i }];
                let (mut tx, mut tz) = (p1.x - p0.x, p1.z - p0.z);
                let len = tx.hypot(tz);
                if len < 1e-9 {
                    (tx, tz) = (1.0, 0.0);
                } else {
                    tx /= len;
                    tz /= len;
                }

                let (nx, nz, hw) = (-tz, tx, s.width * 0.5);
                let fadelen = 8.0f64.max(s.width);
                let fade = if fade_ends { (cum[i].min(total - cum[i]) / fadelen).clamp(0.0, 1.0) as f32 } else { 1.0 };
                let y = s.y as f32;
                let at = |sign: f64| ((s.x + sign * nx * hw) as f32, (s.z + sign * nz * hw) as f32);
                let vertex = |sign: f64| match rome2 {
                    // Rome 2's river block, as its shaders read it (`baked_river`): flow, the place across (0 on BOB's first edge: the
                    // tangent turned left in the files' frame, whose z is the other way: sign -1 here) and along (0 to 1), the alpha lerped
                    // between the points, the foam.
                    true => WaterVertex {
                        x: at(sign).0,
                        y,
                        z: at(sign).1,
                        across: s.flow as f32,
                        u: ((1.0 + sign) * 0.5) as f32,
                        v: (cum[i] / total.max(1e-9)) as f32,
                        flow: s.alpha as f32,
                        fade: s.foam as f32,
                    },
                    // An Attila battle river as the game's block has it (BOB's vertex, `wce_tile_io::attila::river::tessellate`): the
                    // flow in P0.w, the alpha in P1.z and the place across (0 to 1) in P1.w, or the foam of a river of the editor's;
                    // the vanilla shader reads none of them, the editor's river shader (a movie pack) the last three.
                    false if !campaign => WaterVertex {
                        x: at(sign).0,
                        y,
                        z: at(sign).1,
                        across: s.flow as f32,
                        u: (sign * hw) as f32,
                        v: cum[i] as f32,
                        flow: s.alpha as f32,
                        fade: if s.marked { (MARKED_FOAM_BASE + s.foam.clamp(0.0, 1.0)) as f32 } else { (0.5 + 0.5 * sign) as f32 },
                    },
                    false => WaterVertex {
                        x: at(sign).0,
                        y,
                        z: at(sign).1,
                        across: (sign * hw) as f32,
                        u: (sign * hw) as f32,
                        v: cum[i] as f32,
                        flow: s.flow as f32,
                        fade,
                    },
                };

                wt.verts.push(vertex(-1.0));
                wt.verts.push(vertex(1.0));
                foam_sum += s.foam;
                if i != 0 {
                    let a = (2 * (i - 1)) as u32;
                    wt.indices.extend([a, a + 2, a + 1, a + 1, a + 2, a + 3]);
                }
            }

            wt.foam = (foam_sum / samples.len() as f64) as f32;
            ribbons += samples.len();
            new_water.push(wt);
        }

        // A tile decompiled from the packs has no river splines: the water surface baked into its terrain mesh (Rome 2's river tiles).
        let mut baked = false;
        if rivers == 0
            && self.display.show_water
            && let Some(wt) = super::baked_river::baked_rivers(&self.project.own_dir(), self.extent_z(), u)
        {
            baked = true;
            ribbons += wt.verts.len();
            new_water.push(wt);
        }

        // The sea plane. Lakes are not the sea: a lakes tile has its water as SIMPLE_MESH_INSTANCE water planes (water_plane models scaled
        // over the lake, at the lake's own height: -6.9 m on lakes/10x10/aa), drawn as models.
        // It reaches the horizon as the game's does (its mesh's rings go out to 28.8 km around the camera, docs/re/water.md): cut at the
        // tile's border, the sea ended in a straight edge short of the horizon, the sky showing under it.
        let has_sea = self.water_sea || !crate::tk_ground::is_three_kingdoms(&self.project.dir);
        let sea = self.display.show_sea && !self.clip_to_tile && has_sea;
        if sea {
            let r = (SEA_REACH_M / self.unit()) as f32;
            let (cx, cz) = (self.extent_x() as f32 * 0.5, self.extent_z() as f32 * 0.5);
            let (x0, z0, x1, z1) = (cx - r, cz - r, cx + r, cz + r);
            let v = |x: f32, z: f32| WaterVertex { x, y: 0.0, z, across: 0.0, u: x, v: z, flow: 0.0, fade: 1.0 };
            new_water.push(Water {
                river: false,
                foam: 0.0,
                verts: vec![v(x0, z0), v(x1, z0), v(x0, z1), v(x1, z1)],
                indices: vec![0, 2, 1, 1, 2, 3],
                ..Default::default()
            });
        }

        for mut wt in new_water {
            if wt.river && self.context_lifts {
                for v in &mut wt.verts {
                    v.y += self.context_lift(v.x, v.z);
                }
            }

            self.water_version += 1;
            wt.version = self.water_version;
            let e = scene.add(layer, Float4x4::IDENTITY, Payload::Water(wt), self.source(TERRAIN));
            self.water_entities.push(e);
        }

        self.water_note = if rivers != 0 || baked || sea {
            let what = if baked {
                format!("the rivers baked into the terrain mesh ({ribbons} vertices)")
            } else {
                format!("{rivers} river spline(s) ({ribbons} samples)")
            };
            format!("{what}{}", if sea { ", the sea at 0 m" } else { "" })
        } else {
            "no water in this tile".to_owned()
        };
    }

    // ---- tile links (read-only view)

    /// World metres of an entry cell: the cell row y counts from the +z edge (y = cells_y - 1 - floor(z / 128), measured against the river
    /// targets of osgiliath).
    pub fn cell_rect(&self, x: i32, y: i32) -> (f32, f32, f32, f32) {
        let rows = if self.project.info.cells_y != 0 { self.project.info.cells_y as i32 } else { 1 };
        let x0 = x as f32 * 128.0;
        let z0 = (rows - 1 - y) as f32 * 128.0;
        (x0, z0, x0 + 128.0, z0 + 128.0)
    }

    /// The entry's TILE_LINK rules and TILE_LINK_TARGETs: targets first, then the rules, in the entry's order.
    pub fn link_cells(&self) -> Vec<LinkCell> {
        let Some(entry) = &self.project.entry else { return vec![] };
        let mut out = entry
            .link_targets()
            .into_iter()
            .map(|t| LinkCell {
                x: t.x,
                y: t.y,
                text: format!("offers a {} join at cell ({}, {})", t.tile_set, t.x, t.y),
                set: t.tile_set,
                equals: true,
                target: true,
            })
            .collect::<Vec<_>>();

        for l in entry.links() {
            let equals = l.test != "TLT_NOT_EQUALS";
            let text = format!(
                "cell ({}, {}) {}{}, base point ({}, {}){}, blend {} px{}",
                l.x,
                l.y,
                if equals { "must be " } else { "must not be " },
                l.link_set,
                l.base_x,
                l.base_y,
                if l.is_entry { ", entry" } else { "" },
                l.blend_size,
                if l.no_offline_blend { ", no offline blend" } else { "" }
            );

            out.push(LinkCell { x: l.x, y: l.y, set: l.link_set, text, equals, target: false });
        }

        out
    }

    /// Where a road leaves the tile: the middle of each edge the entry's rules say a road set's tile (`roads`, `roads_stone`,
    /// `roads_mountain`...) must be past (a "must be" rule on a cell just outside the tile), world metres, on the ground. A road drawn to
    /// one meets the neighbour's road there. Each once, in the rules' order.
    pub fn road_link_points(&self) -> Vec<Float3> {
        let Some(entry) = &self.project.entry else { return vec![] };
        let info = &self.project.info;
        let (w, h) = (info.cells_x.max(1) as i32, info.cells_y.max(1) as i32);
        let (ex, ez) = (w as f32 * 128.0, h as f32 * 128.0);
        let mut out: Vec<Float3> = vec![];
        for l in entry.links() {
            let road = l.link_set == "roads" || l.link_set.starts_with("roads_");
            let just_past = ((l.x == -1 || l.x == w) && (0..h).contains(&l.y)) || ((l.y == -1 || l.y == h) && (0..w).contains(&l.x));
            if !road || l.test == "TLT_NOT_EQUALS" || !just_past {
                continue;
            }

            // The cell's middle brought onto the tile: the middle of the edge it shares with it.
            let (x0, z0, x1, z1) = self.cell_rect(l.x, l.y);
            let (x, z) = (((x0 + x1) * 0.5).clamp(0.0, ex), ((z0 + z1) * 0.5).clamp(0.0, ez));
            if !out.iter().any(|p| (p.x - x).abs() < 0.5 && (p.z - z).abs() < 0.5) {
                out.push(Float3::new(x, self.terrain_height(x, z), z));
            }
        }

        out
    }

    pub fn links_drawn(&self) -> bool {
        self.links_entity != 0
    }

    fn rebuild_links(&mut self, scene: &mut RenderScene, layer: LayerId) {
        if self.links_entity != 0 {
            scene.remove(self.links_entity);
        }

        self.links_entity = 0;
        self.links_dirty = false;
        if !self.display.show_links {
            return;
        }

        let cells = self.link_cells();
        if cells.is_empty() {
            return;
        }

        let mut o = Overlay { pickable: false, ..Default::default() };
        let sub_n = 8;
        for c in &cells {
            let (x0, z0, x1, z1) = self.cell_rect(c.x, c.y);
            let fill = link_colour(
                &c.set,
                if c.target {
                    0.55
                } else if c.equals {
                    0.30
                } else {
                    0.20
                },
            );
            let line = link_colour(&c.set, 1.0);
            let at = |x: f32, z: f32| Float3::new(x, self.terrain_height(x, z) + 0.6, z);

            // The cell draped over the ground: sub_n x sub_n quads.
            for j in 0..sub_n {
                for i in 0..sub_n {
                    let xa = x0 + (x1 - x0) * i as f32 / sub_n as f32;
                    let xb = x0 + (x1 - x0) * (i + 1) as f32 / sub_n as f32;
                    let za = z0 + (z1 - z0) * j as f32 / sub_n as f32;
                    let zb = z0 + (z1 - z0) * (j + 1) as f32 / sub_n as f32;
                    o.triangle(at(xa, za), at(xa, zb), at(xb, zb), fill);
                    o.triangle(at(xa, za), at(xb, zb), at(xb, za), fill);
                }
            }

            // Outline; a rule that must NOT hold gets a cross as well, a target a pole at the cell's centre.
            let seg = 12;
            for s in 0..seg {
                let (a, b) = (s as f32 / seg as f32, (s + 1) as f32 / seg as f32);
                o.line(at(x0 + (x1 - x0) * a, z0), at(x0 + (x1 - x0) * b, z0), line);
                o.line(at(x0 + (x1 - x0) * a, z1), at(x0 + (x1 - x0) * b, z1), line);
                o.line(at(x0, z0 + (z1 - z0) * a), at(x0, z0 + (z1 - z0) * b), line);
                o.line(at(x1, z0 + (z1 - z0) * a), at(x1, z0 + (z1 - z0) * b), line);
            }

            if !c.equals && !c.target {
                for s in 0..seg {
                    let (a, b) = (s as f32 / seg as f32, (s + 1) as f32 / seg as f32);
                    o.line(at(x0 + (x1 - x0) * a, z0 + (z1 - z0) * a), at(x0 + (x1 - x0) * b, z0 + (z1 - z0) * b), line);
                    o.line(at(x0 + (x1 - x0) * a, z1 - (z1 - z0) * a), at(x0 + (x1 - x0) * b, z1 - (z1 - z0) * b), line);
                }
            }

            if c.target {
                let m = at((x0 + x1) * 0.5, (z0 + z1) * 0.5);
                o.line(m, Float3::new(m.x, m.y + 40.0, m.z), line);
                // The C++ code's 1.5707963f, which is not FRAC_PI_2 as a float.
                #[allow(clippy::approx_constant, reason = "the C++ code's constant: the float below FRAC_PI_2")]
                const QUARTER: f32 = 1.570_796_3;
                for s in 0..4 {
                    let (a, b) = (s as f32 * QUARTER, (s + 1) as f32 * QUARTER);
                    o.line(
                        Float3::new(m.x + a.cos() * 8.0, m.y + 40.0, m.z + a.sin() * 8.0),
                        Float3::new(m.x + b.cos() * 8.0, m.y + 40.0, m.z + b.sin() * 8.0),
                        line,
                    );
                }
            }
        }

        self.links_entity = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(self.shown_overlay(o)), self.source(TERRAIN));
    }

    /// The automatic no-go areas, given by the tool (stage B's final heights, `WaterFields::no_go_outlines` in metres); `None` until worked
    /// out.
    pub fn set_auto_nogos(&mut self, nogos: Option<Vec<Vec<[f32; 2]>>>) {
        self.auto_nogos = nogos.map(Arc::new);
        self.nogo_dirty = true;
    }

    pub fn auto_nogos(&self) -> Option<&[Vec<[f32; 2]>]> {
        self.auto_nogos.as_deref().map(Vec::as_slice)
    }

    /// The automatic no-go areas' outlines draped over the ground (red, as the NOGO polygons), while they show.
    fn rebuild_auto_nogos(&mut self, scene: &mut RenderScene, layer: LayerId) {
        if self.nogo_entity != 0 {
            scene.remove(self.nogo_entity);
        }

        self.nogo_entity = 0;
        self.nogo_dirty = false;
        let Some(nogos) = self.auto_nogos.clone().filter(|_| self.display.show_auto_nogo) else { return };
        let mut o = Overlay { pickable: false, ..Default::default() };
        let line = overlay_colour(1.0, 0.25, 0.15, 1.0);
        let at = |x: f32, z: f32| Float3::new(x, self.terrain_height(x, z) + 0.6, z);
        for poly in nogos.iter() {
            for (k, a) in poly.iter().enumerate() {
                let b = poly[(k + 1) % poly.len()];
                // Long edges in steps, to follow the ground.
                let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / 4.0).ceil().max(1.0) as usize;
                for s in 0..n {
                    let (t0, t1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
                    let p = |t: f32| at(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                    o.line(p(t0), p(t1), line);
                }
            }
        }

        if !o.lines.is_empty() {
            self.nogo_entity = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(self.shown_overlay(o)), self.source(TERRAIN));
        }
    }

    // ---- publishing

    pub(crate) fn update_terrain(&mut self, scene: &mut RenderScene, first: bool) {
        // The heights as they were the last time: the grid and the normal map are kept (a paint stroke changes only the ground's maps;
        // making the grid, the normal map and the water again cost a frame each dab on a city).
        // In a map context the tile's own heights fade to the LF at its edges as the export's do (`faded_height_at`), as the game would
        // draw it: a step to the neighbours' faded edges cast a long shadow line. Not a tile decompiled from the packs: its heights are
        // the game's final ones already (faded, and blended to its links: Rome 2's Carthage keeps -20 m along its sea edges, which the
        // fade to 0 lifted out of the sea), and faded again they dipped along every edge.
        let decompiled = self.project.own_dir().join(TERRAIN_CARRIED_DIR).is_dir();
        let faded = self.clip_to_tile && self.context_lf.is_some() && !decompiled;
        let heights = (self.project.height.as_ref().map(HeightField::version), self.clip_to_tile, faded);
        let same_heights = !first && self.terrain_entity != 0 && self.terrain_grid.as_ref().is_some_and(|(k, _, _)| *k == heights);

        // Where the heights changed since (the same field: its data where it was; another one is all new), in the grid's cells.
        let changed = self.project.height.as_mut().and_then(HeightField::take_changed);
        let same_field = self
            .terrain_grid
            .as_ref()
            .is_some_and(|((v, clip, fade), _, _)| v.map(|v| v.0) == heights.0.map(|v| v.0) && *clip == heights.1 && *fade == heights.2);
        self.heights_changed = changed
            .filter(|_| same_field && !first && !self.clip_to_tile)
            .map(|(x0, y0, x1, y1)| [x0 as i32, y0 as i32, x1 as i32, y1 as i32]);
        if !same_heights {
            // Landscape rivers lie on the terrain; the link cells are draped over it.
            self.water_dirty = true;
            self.links_dirty = true;
            self.nogo_dirty = true;

            // The buildings' footprints lie on the ground.
            if self.display.tech.on(super::TechKind::Footprints) {
                self.tech_changed();
            }
        }

        // The scene's terrain lets go of its material and skin: the maps are written in place below instead of copied (they are shared until
        // then).
        if !first && let Some(Payload::Terrain(old)) = scene.find_mut(self.terrain_entity).map(|e| &mut e.payload) {
            old.material = None;
            old.skin = None;
        }

        let kept = self.terrain_grid.as_ref().filter(|_| same_heights).map(|(_, w, t)| (*w, t.clone()));
        let (world, t) = if let Some((world, grid)) = kept {
            let mut t = grid;
            t.lf = self.context_lf.clone();
            t.material = self.ground_material(&t, true);
            if t.material.is_none() {
                t.skin = self.ground_skin();
            }

            (world, t)
        } else if let Some(hf) = &self.project.height {
            // The renderer cuts the grid into patches with LODs, the full resolution costs nothing far away.
            self.terrain_stride = 1;
            let stride = self.terrain_stride;
            let p = &self.project;
            // The pixels drawn: all, or the tile's own cells (the border cut off).
            let (px0, pz0, px1, pz1) = if self.clip_to_tile && p.bordered() {
                let (bx, bz) = ((p.border_m() / p.mpp_x()).round() as i32, (p.border_m() / p.mpp_z()).round() as i32);
                let (ix, iz) = (
                    ((p.border_m() + self.extent_x()) / p.mpp_x()).round() as i32,
                    ((p.border_m() + self.extent_z()) / p.mpp_z()).round() as i32,
                );
                (bx, bz, ix.min(hf.width() as i32 - 1), iz.min(hf.height() as i32 - 1))
            } else {
                (0, 0, hf.width() as i32 - 1, hf.height() as i32 - 1)
            };

            let heights_key = heights;
            let mut t = Terrain { nx: ((px1 - px0) / stride + 1).max(2), nz: ((pz1 - pz0) / stride + 1).max(2), ..Default::default() };
            let k = (p.mpp_z() / p.mpp_x()) as f32;
            t.step = (p.mpp_x() * f64::from(stride)) as f32;
            t.origin_x = (f64::from(px0) * p.mpp_x() - p.border_m()) as f32;
            t.origin_z = (f64::from(pz0) * p.mpp_z() - p.border_m()) as f32 / k;
            let (nx, unit) = (t.nx, p.unit_scale);
            // Over the cells its mask leaves out the ground goes down out of the way of the tiles there, as a neighbour's does.
            let mask = Mask::of(p.entry.as_ref().filter(|_| self.clip_to_tile), (self.extent_x(), self.extent_z()));
            let mut heights = vec![0.0; t.nx as usize * t.nz as usize];
            heights.par_chunks_mut(nx as usize).enumerate().for_each(|(j, row)| {
                for (i, h) in row.iter_mut().enumerate() {
                    let x = (px0 + i as i32 * stride).min(px1) as u32;
                    let y = (pz0 + j as i32 * stride).min(pz1) as u32;
                    let (xm, zm) = (f64::from(x) * p.mpp_x() - p.border_m(), f64::from(y) * p.mpp_z() - p.border_m());
                    let own = if faded { p.faded_height_at(xm, zm) } else { hf.metres(x, y) };
                    *h = ((own - mask.as_ref().map_or(0.0, |m| RING_DROP * m.depth(xm, zm))) / unit) as f32;
                }
            });

            t.heights = Arc::new(heights);
            t.lod = true;
            let mut w = Float4x4::IDENTITY;
            w.m[2][2] = k;
            self.terrain_grid = Some((heights_key, w, t.clone()));
            t.lf = self.context_lf.clone();
            t.material = self.ground_material(&t, false);
            if t.material.is_none() {
                t.skin = self.ground_skin();
            }

            (w, t)
        } else {
            let t = Terrain::flat(
                (self.extent_x().max(self.extent_z()) * 0.5) as f32,
                "terrain/textures/battle/default/grass/0_su_diffuse.dds",
                8.0,
            );
            (translation(Float3::new((self.extent_x() * 0.5) as f32, 0.0, (self.extent_z() * 0.5) as f32)), t)
        };

        let mut t = t;
        self.terrain_version += 1;
        t.version = self.terrain_version;
        t.cuts = self.ground_cuts.shown.clone();
        if first {
            self.terrain_entity = scene.add(self.layer, world, Payload::Terrain(t), self.source(TERRAIN));
        } else {
            scene.update_payload(self.terrain_entity, Payload::Terrain(t));
        }
    }

    pub(crate) fn add_item_entities(&mut self, scene: &mut RenderScene, layer: LayerId, elem: usize) {
        if !self.shown(elem) {
            return;
        }

        let pieces = if self.tscene().type_of(elem) == "VEGETATION_INSTANCE" {
            self.model_of(elem).filter(|m| m.ok).and_then(|_| self.vegetation_instance_model(elem)).map(|m| vec![m])
        } else {
            self.model_of(elem).filter(|m| m.ok).map(|m| m.pieces.clone())
        };

        if let Some(pieces) = pieces {
            let w = self.drawn_matrix(elem);

            // Trees (rigidleaf_v3 / rigidbranch_v3) read POSITION4 as (tint and wind seed, 1 - dissolve, burn): a seed per instance, nothing
            // dissolved (0 discards every leaf).
            let p4 = if self.tscene().type_of(elem) == "VEGETATION_INSTANCE" {
                let seed = ((elem as u32).wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0;
                [seed, 1.0, 0.0, 1000.0]
            } else {
                [0.0, 0.0, 0.0, self.opacity_w(elem)]
            };

            // The building's saved destruction level, unless a piece was given its own this session.
            let levels = self.model_of(elem).map_or(1, |m| m.levels);
            let saved = self.saved_destruction_level(elem, levels);
            let (mut first, mut count) = (0, 0u8);
            for (i, piece) in pieces.into_iter().enumerate() {
                let props = self.piece_props.get(&(elem, i));
                let w = w * self.composite_local(elem, i);
                let world = props.map_or(w, |p| w * piece_local(p));
                let model = self.piece_file(
                    &piece,
                    props.map_or(saved, |p| if p.destruction_level < 0 { saved } else { p.destruction_level }),
                    self.piece_levels(elem, i),
                );
                // POSITION5.w > 0 lets the rigid shaders put snow on the instance while it snows (they gate it on g_snowing_intensity too).
                // ASSUMPTION: every placed building and prop takes snow (the engine's per-instance value was not traced).
                // A building's or a mesh's look (its piece's own once edited): the opacity, and on fire the burn amount (POSITION6.x). A tree
                // carries its untilted matrix in POSITION5..7 instead (`untilted_rows`).
                let (p4, [p5, p6, p7], burning) = if self.tscene().type_of(elem) == "VEGETATION_INSTANCE" {
                    (p4, self.untilted_piece_rows(elem, i), false)
                } else {
                    let look = self.piece_props_or_building(elem, i);
                    let (p6, burning) = self.burn_of(elem, i, &look);
                    ([p4[0], p4[1], p4[2], opacity_w(look.opacity)], [[0.0, 0.0, 0.0, 1.0], p6, [0.0; 4]], burning)
                };

                let mi = MeshInstance { model, lod: true, p4, p5, p6, p7, burning, ..Default::default() };
                let e = scene.add(layer, world, Payload::MeshInstance(mi), self.source(item_of(elem)));
                if props.is_some_and(|p| !p.visible)
                    && let Some(en) = scene.find_mut(e)
                {
                    en.visible = false;
                }

                // The pieces of a building get consecutive ids.
                if count == 0 {
                    first = e;
                }

                count = count.wrapping_add(1);
            }

            self.first_entity[elem] = first;
            self.entity_count[elem] = count;
            if !self.selectable(elem) {
                for k in 0..u64::from(count) {
                    if let Some(en) = scene.find_mut(first + k as EntityId) {
                        en.locked = true;
                    }
                }
            }
        }

        // A projected decal paints the ground (and anything else) inside its box; its key is the decal's model.
        if self.tscene().type_of(elem) == "ProjectedDecalInstance"
            && let Some(model) = self.tscene().get(elem, "key").filter(|k| !k.is_empty())
        {
            let tiled = self.tscene().get(elem, "tiled").is_some_and(|v| v == "true");
            let parallax = self.tscene().get(elem, "parallax_scale").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
            let decal = Decal { model: model.replace('\\', "/"), tiled, opacity: 1.0, parallax };
            let e = scene.add(layer, self.drawn_matrix(elem), Payload::Decal(decal), self.source(item_of(elem)));
            self.first_entity[elem] = e;
            self.entity_count[elem] = 1;
            if !self.selectable(elem)
                && let Some(en) = scene.find_mut(e)
            {
                en.locked = true;
            }
        }

        // A point light (point_light).
        if self.tscene().type_of(elem) == "POINT_LIGHT_INSTANCE" {
            let light = self.point_light(elem);
            let e = scene.add(layer, self.shown_matrix(elem), Payload::PointLight(light), self.source(item_of(elem)));
            self.first_entity[elem] = e;
            self.entity_count[elem] = 1;
            if !self.selectable(elem)
                && let Some(en) = scene.find_mut(e)
            {
                en.locked = true;
            }
        }

        // A placed effect (autoplay="false" ones wait for a script: not drawn; out of the look's season: not drawn; BOB writes the seasons as a
        // mask into the markers, +0x60). The scale is in metres as BOB writes it (tile scale / unit).
        if let Some(vfx) = self.vfx_emitter(elem) {
            let e = scene.add(layer, self.shown_matrix(elem), Payload::VfxEmitter(vfx), self.source(item_of(elem)));
            self.first_entity[elem] = e;
            self.entity_count[elem] = 1;
            if !self.selectable(elem)
                && let Some(en) = scene.find_mut(e)
            {
                en.locked = true;
            }
        }

        if self.display.show_polygons && self.is_polygon(elem) {
            self.rebuild_polygon(scene, layer, elem);
        }
    }

    /// The phase the game gives this light: the tile's lights in document order (hidden ones too) are the markers file's order (BOB's).
    fn light_phase(&self, elem: usize) -> f32 {
        light_phase(self.type_ordinal.get(elem).copied().unwrap_or(0))
    }

    fn rebuild_polygon(&mut self, scene: &mut RenderScene, layer: LayerId, elem: usize) {
        wce_prof!("tile.publish_polygon");
        self.rebuild_polygon_alone(scene, layer, elem);

        // A deployment zone's other polygons: one of them may be the hole of another's fill.
        let sc = self.tscene();
        if sc.type_of(elem) == "DEPLOYMENT_ZONE_POLYGON_INSTANCE" {
            let els = sc.doc().elements();
            let others = els[elem].parent.and_then(|w| els[w].parent).map(|g| sc.children(g)).unwrap_or_default();
            let others = others.into_iter().filter(|&e| e != elem && self.is_polygon(e) && self.shown(e)).collect::<Vec<_>>();
            for e in others {
                self.rebuild_polygon_alone(scene, layer, e);
            }
        }
    }

    /// A polygon's or line's outline as it is drawn (scene metres, x z): a spline's curve, a road's or a wall's curve, else its points;
    /// and whether it is closed (not a spline; `polygon_closed` not 0).
    pub fn polygon_outline(&self, e: usize) -> (Vec<Float3>, bool) {
        let ty = self.tscene().type_of(e);
        let spline = wce_tile::splines::is_spline(ty);
        let closed = !spline && self.tscene().get(e, "polygon_closed").is_none_or(|v| v != "0");
        // A building spline's curve is closed already when it is (it ends on its first point).
        let closed = closed && !self.is_building_spline(e);
        let points = if spline {
            self.spline_world_curve(e)
        } else if self.is_road(e) {
            self.road_world_curve(e)
        } else if self.is_building_spline(e) {
            self.building_spline_world_curve(e)
        } else if self.is_wall(e) {
            self.wall_world_curve(e)
        } else {
            self.polygon_world_points(e)
        };
        (points, closed)
    }

    /// What the snapping's edges and corners are (scene units, as `polygon_world_points`): each shown polygon's or line's points (a spline:
    /// its curve; closed unless `polygon_closed` is 0) and each shown building's footprint, the box of its model's bounds on the ground
    /// (closed). `skip`'s own are left out.
    pub fn snap_outlines(&self, skip: Option<usize>) -> Vec<(Vec<Float3>, bool)> {
        let mut out = vec![];
        for &e in self.instances() {
            if Some(e) == skip || !self.shown(e) {
                continue;
            }

            let ty = self.tscene().type_of(e);
            if self.is_polygon(e) {
                let spline = wce_tile::splines::is_spline(ty);
                let closed = !spline && self.tscene().get(e, "polygon_closed").is_none_or(|v| v != "0") && !self.is_building_spline(e);
                let points = if spline {
                    self.spline_world_curve(e)
                } else if self.is_road(e) {
                    self.road_world_curve(e)
                } else if self.is_building_spline(e) {
                    self.building_spline_world_curve(e)
                } else if self.is_wall(e) {
                    self.wall_world_curve(e)
                } else {
                    self.polygon_world_points(e)
                };
                if points.len() > 1 {
                    out.push((points, closed));
                }
            } else if ty == "BUILDING_INSTANCE"
                && let Some(m) = self.model_of(e).filter(|m| m.ok && m.resolved)
            {
                let w = self.world_matrix(e);
                let corners = [(m.bmin.x, m.bmin.z), (m.bmax.x, m.bmin.z), (m.bmax.x, m.bmax.z), (m.bmin.x, m.bmax.z)];
                out.push((corners.iter().map(|&(x, z)| w.transform_point(Float3::new(x, 0.0, z))).collect(), true));
            }
        }

        out
    }

    /// A polygon's colour and its entries in the overlay colour table: its type's; a deployment polygon's by its zone's alliance and its
    /// own type (`deployment_variant`).
    fn polygon_paint(&self, elem: usize) -> ([f32; 3], (usize, usize, usize)) {
        let sc = self.tscene();
        let ty = sc.type_of(elem);
        if ty == "AI_HINT_POLYGON_INSTANCE" {
            let v = super::index::ai_hint_variant(&sc.get(elem, "hint_type").unwrap_or_default());
            return (super::index::ai_hint_colour(v), super::index::ai_hint_slots(v));
        }

        if ty == "SIEGE_AI_POLYGON_INSTANCE" && super::index::is_siege_boundary(&sc.name(elem)) {
            let b = super::index::SIEGE_BOUNDARY;
            return (polygon_colour(b), super::index::polygon_slots(b));
        }

        if ty != "DEPLOYMENT_ZONE_POLYGON_INSTANCE" {
            return (polygon_colour(ty), super::index::polygon_slots(ty));
        }

        let els = sc.doc().elements();
        let alliance = els[elem].parent.and_then(|w| els[w].parent).and_then(|g| sc.get(g, "alliance_id")).unwrap_or_default();
        let v = super::index::deployment_variant(&alliance, &sc.get(elem, "deployment_polygon_type").unwrap_or_default());
        (super::index::deployment_colour(v), super::index::deployment_slots(v))
    }

    /// What a polygon's fill leaves out: a deployment zone's standard additive polygon is less the subtractive ones of its zone (CA's
    /// attacker zone is the map less a hole around the settlement); `None`: not filled (a zone's subtractive and guerrilla exclusion
    /// polygons are lines, filled they hid the zone's hole).
    fn zone_holes(&self, elem: usize) -> Option<Vec<Vec<Float3>>> {
        let sc = self.tscene();
        if sc.type_of(elem) != "DEPLOYMENT_ZONE_POLYGON_INSTANCE" {
            return Some(vec![]);
        }

        let kind = |e: usize| sc.get(e, "deployment_polygon_type").unwrap_or_default();
        if kind(elem) != "DZPT_ADDITIVE" {
            return None;
        }

        // The zone: the group above the polygon's `children` wrapper.
        let els = sc.doc().elements();
        let Some(group) = els[elem].parent.and_then(|w| els[w].parent) else { return Some(vec![]) };
        Some(
            sc.children(group)
                .into_iter()
                .filter(|&e| e != elem && kind(e) == "DZPT_SUBSTRACTIVE")
                .map(|e| self.polygon_world_points(e))
                .collect(),
        )
    }

    /// The polygon's (or line's) shapes, painted on the surfaces: filled when it is a closed polygon, its edges as ribbons, in its type's
    /// colour. The colours are entries of the overlay colour table: a change of the look does not come here.
    fn rebuild_polygon_alone(&mut self, scene: &mut RenderScene, layer: LayerId, elem: usize) {
        self.polygons_touched.remove(&elem);
        let mut o = Overlay { pickable: false, ..Default::default() };
        let (points, closed) = self.polygon_outline(elem);
        let (_, (fill, outline, line)) = self.polygon_paint(elem);
        if closed
            && points.len() > 2
            && let Some(holes) = self.zone_holes(elem)
        {
            super::areas::fill(&points, &holes, overlay_slot(fill), &mut o);
        }

        // Corners on a polygon's own points only (not on a spline's, a road's or a wall's curve samples).
        let curve = wce_tile::splines::is_spline(self.tscene().type_of(elem))
            || self.is_road(elem)
            || self.is_wall(elem)
            || self.is_building_spline(elem);
        let colours = EdgeColours { middle: overlay_slot(outline), line: overlay_slot(line) };
        edge_strip(&points, closed, !curve, EDGE_HALF, colours, &mut o);

        if self.is_wall(elem) {
            self.wall_overlay(elem, &mut o);
        }

        let o = self.shown_overlay(o);
        match self.outline_entity.get(&elem).copied().filter(|&e| scene.find(e).is_some()) {
            Some(e) => scene.update_payload(e, Payload::Overlay(o)),
            None => {
                let e = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(o), self.source(item_of(elem)));
                self.outline_entity.insert(elem, e);
            }
        }
    }

    /// The marker types left to make again for where the camera is now: about a sixth of the markers a frame, each type in turn (all at
    /// once was a stutter every 20 m of a pan).
    fn follow_lod_eye(&mut self, scene: &mut RenderScene) {
        const FRAMES: usize = 6;
        let types = self.lod_wanted.len();
        if types == 0 {
            return;
        }

        let mut left = self.markers.x.len() / FRAMES + 1;
        for _ in 0..types {
            let t = self.lod_next % types;
            self.lod_next = t + 1;
            if !std::mem::take(&mut self.lod_wanted[t]) {
                continue;
            }

            self.rebuild_batch(scene, t);
            let begin = &self.markers.group_begin;
            let size = begin.get(t + 1).map_or(0, |&end| (end - begin[t]) as usize);
            if size >= left {
                break;
            }

            left -= size;
        }

        if !self.lod_wanted.contains(&true) {
            self.lod_wanted.clear();
        }
    }

    /// Whether a type's markers are hidden: the type is or, in a Three Kingdoms tile, the polygons are and it is one of theirs (a
    /// decompiled tile's vegetation exclusions have a marker each at their origin).
    pub(super) fn markers_hidden(&self, type_name: &str) -> bool {
        self.display.hidden_types.contains(type_name)
            || (!self.display.show_polygons && is_polygon_type(type_name) && crate::tk_ground::is_three_kingdoms(&self.project.dir))
    }

    fn rebuild_batch(&mut self, scene: &mut RenderScene, type_: usize) {
        wce_prof!("tile.rebuild_batch");
        if type_ >= self.batch_entity.len() || self.batch_entity[type_] == 0 {
            return;
        }

        // A buffer of its own in the renderer: the markers' level of detail makes them again as the camera moves, and a batch in the
        // overlays' shared cache made the renderer collect every overlay of the scene again (19 ms on a large tile, every 20 m of a pan).
        let mut o = Overlay { pickable: false, own_buffer: true, ..Default::default() };
        let name = &self.idx.type_names[type_];
        let st = self.idx.style[type_];
        if !self.markers_hidden(name) {
            let lim = self.lod_distance(name);
            let lim2 = lim * lim;
            let eye = self.lod_eye;
            let cull = self.display.lod && eye.x < 1e29;
            let mk = &self.markers;
            let (b, e) = (mk.group_begin[type_] as usize, mk.group_begin[type_ + 1] as usize);
            let near = |i: usize| {
                let (dx, dy, dz) = (mk.x[i] - eye.x, mk.y[i] - eye.y, mk.z[i] - eye.z);
                dx * dx + dy * dy + dz * dz <= lim2
            };

            let visible = if cull { (b..e).filter(|&i| near(i)).count() } else { e - b };
            o.lines.reserve(visible * if st.cross { 6 } else { 24 });
            let h = st.size * 0.5;
            for i in b..e {
                let (px, py, pz) = (mk.x[i], mk.y[i], mk.z[i]);
                if cull && !near(i) {
                    continue;
                }

                if st.cross {
                    o.line(Float3::new(px - h, py + 0.4, pz), Float3::new(px + h, py + 0.4, pz), st.color);
                    o.line(Float3::new(px, py + 0.4, pz - h), Float3::new(px, py + 0.4, pz + h), st.color);
                    o.line(Float3::new(px, py, pz), Float3::new(px, py + st.size, pz), st.color);
                } else {
                    o.box_wire(Float3::new(px - h, py - h, pz - h), Float3::new(px + h, py + h, pz + h), st.color);
                }
            }
        }

        // Unchanged (no marker of this type crossed its draw distance): nothing to upload again.
        let o = self.shown_overlay(o);
        let entity = self.batch_entity[type_];
        if scene.find(entity).is_some_and(|en| matches!(&en.payload, Payload::Overlay(old) if *old == o)) {
            return;
        }

        scene.update_payload(entity, Payload::Overlay(o));
    }

    /// Puts the tile into `layer`. `keep_terrain`: the heights did not change (a structural edit of the instances): the terrain entity stays,
    /// so its patches are not built again; its ground is still brought up to date (a paint stroke in the same frame as a structural edit
    /// is republished through here, and its maps were left out).
    pub(crate) fn publish_items(&mut self, scene: &mut RenderScene, layer: LayerId, keep_terrain: bool) {
        wce_prof!("tile.publish");

        // The pieces' properties are by element, and this starts from the elements as they are.
        if std::mem::take(&mut self.changes).iter().any(|c| !matches!(c, super::shift::ViewChange::Shown)) {
            self.piece_props.clear();
            self.piece_pending.clear();
        }

        let keep_terrain =
            keep_terrain && self.scene_key == scene_key(scene) && self.terrain_entity != 0 && scene.find(self.terrain_entity).is_some();
        if keep_terrain {
            scene.clear_layer_except(layer, self.terrain_entity);
        } else {
            scene.clear_layer(layer);
        }

        self.scene_key = scene_key(scene);
        self.layer = layer;

        // Cleared with the layer; rebuilt by the next update_view.
        self.water_entities.clear();
        self.ground_cuts_layer_cleared();
        self.reset_columns();
        self.reset_tech();
        self.reset_collapses();
        self.water_dirty = true;
        self.links_entity = 0;
        self.links_dirty = true;
        self.nogo_entity = 0;
        self.nogo_dirty = true;
        self.contours_layer_cleared();
        self.sight_layer_cleared();
        self.changes_layer_cleared();
        let n = self.idx.type_.len();
        self.first_entity = vec![0; n];
        self.entity_count = vec![0; n];
        self.outline_entity.clear();
        self.polygons_touched.clear();
        self.wall_preview_cleared();
        self.road_entities.clear();
        self.road_items_shown = false;
        self.biome_view_cleared();
        self.building_splines_cleared();
        self.last_highlight = None;
        let pieces = self.instances.iter().filter_map(|&e| self.model_of(e).filter(|m| m.ok)).map(|m| m.pieces.len()).sum::<usize>();
        scene.reserve(pieces + self.instances.len() / 16 + 64);
        self.update_terrain(scene, !keep_terrain);

        {
            wce_prof!("tile.publish_items");
            for e in self.instances.clone() {
                self.add_item_entities(scene, layer, e);
            }

            self.polygons_published = self.display.show_polygons;
        }

        {
            wce_prof!("tile.publish_vegetation");
            self.update_list_trees(scene, layer, true);
            self.update_grass(scene, layer, true);
        }

        let types = self.idx.type_names.len();
        self.batch_entity = vec![0; types];
        for t in 0..types {
            if self.markers.group_begin[t + 1] != self.markers.group_begin[t] {
                self.batch_entity[t] = scene.add(layer, Float4x4::IDENTITY, empty_marker_batch(), self.source(TERRAIN));
            }
        }

        self.dirty_type = vec![0; types];
        // A buffer of its own in the renderer: the highlight changes with the selection and the camera, and the first change of an overlay
        // in the shared cache collected every overlay of the scene again (30 ms on wildmen_city_a medium after adding a building).
        let h = Overlay { depth_test: false, pickable: false, own_buffer: true, ..Default::default() };
        self.overlay_entity = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(h), self.source(TERRAIN));
        let mask = Overlay { pickable: false, selection_mask: true, ..Default::default() };
        self.mask_entity = scene.add(layer, Float4x4::IDENTITY, Payload::Overlay(mask), self.source(TERRAIN));
        self.last_mask = None;
        self.meshed_for = (vec![], u64::MAX);
        self.markers_dirty = true;
        self.hidden_signature = u64::MAX;
        self.lod_eye = Float3::new(1e30, 1e30, 1e30);
    }

    /// A point light, as the game builds it from point_light_marker.markers (fn 0x10407e90): radius, colour, colour_scale, colour_min,
    /// the animation and its speeds; the falloff is always smooth there (falloff_type is not read) and the phase comes from the game's
    /// random generator, not random_offset.
    fn point_light(&self, elem: usize) -> PointLight {
        point_light_of(self.tscene().doc(), elem, self.light_phase(elem))
    }
}

impl Tile {
    /// A piece's POSITION6 and whether it draws with the fire shaders: its look's, or the burning sequence's preview (fire.rs).
    pub(crate) fn burn_of(&self, elem: usize, piece: usize, look: &PieceProps) -> ([f32; 4], bool) {
        match self.fire_look(elem, piece) {
            Some((amount, _)) => ([amount, 0.0, 0.0, 0.0], true),
            None => (burn_row(look), look.burn),
        }
    }
}

/// POSITION6 of a piece: x the burn amount, which the fire shaders char the colour by (TEd hands `burn_amount` to the renderer, the
/// engine puts it there; in a battle the engine ramps it up while the building burns). The plain shaders do not read x.
fn burn_row(p: &PieceProps) -> [f32; 4] {
    [p.burn_amount.clamp(0.0, 1.0), 0.0, 0.0, 0.0]
}

/// `set_highlight`'s hot point that means a light's radius handle (it is being dragged).
pub const LIGHT_RADIUS_HANDLE: usize = usize::MAX;

/// `set_highlight`'s hot point that means a civilian shelter's target handle (it is being dragged).
pub const SHELTER_TARGET_HANDLE: usize = usize::MAX - 1;

/// How far the sea reaches around a tile (metres): the game's sea mesh's outer ring (RenderDoc, coast.rdc; docs/re/water.md).
const SEA_REACH_M: f64 = 28_768.5;

/// POSITION4.w of an opacity (`Tile::opacity_w`).
fn opacity_w(opacity: f32) -> f32 {
    (opacity.clamp(0.0, 1.0) * 1000.0).round()
}

/// A POINT_LIGHT_INSTANCE's light from its attributes (`phase`: its animation's, see `light_phase`); the preview draws one too.
pub(crate) fn point_light_of(doc: &wce_formats::xml_doc::XmlDoc, elem: usize, phase: f32) -> PointLight {
    let num = |k: &str, d: f32| doc.get(elem, k).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(d);
    let c = doc.get(elem, "colour").and_then(|v| wce_tile::properties::parse_colour(&v)).unwrap_or([1.0; 4]);
    let speed = doc.get(elem, "animation_speed_scale").and_then(|v| wce_tile::properties::parse_vec2(&v)).unwrap_or([0.0; 2]);
    let animation = match doc.get(elem, "animation_type").as_deref() {
        Some("LAT_RADIUS_SIN") => 1,
        Some("LAT_RADIUS_SIN_SIN") => 2,
        _ => 0,
    };

    PointLight {
        colour: [c[0], c[1], c[2]],
        colour_scale: num("colour_scale", 1.0),
        colour_min: num("colour_min", 0.0),
        radius: num("radius", 1.0),
        smooth: true,
        animation,
        speed,
        phase,
    }
}

impl Tile {
    /// A VFXInstance's effect, when it plays (an effect is set, autoplay is on and it is in the terrain look's season).
    fn vfx_emitter(&self, elem: usize) -> Option<VfxEmitter> {
        let doc = self.tscene().doc();
        if self.tscene().type_of(elem) != "VFXInstance" || doc.get(elem, "autoplay").is_some_and(|v| v == "false") || !self.in_season(elem)
        {
            return None;
        }

        let effect = doc.get(elem, "vfx").filter(|v| !v.is_empty())?;
        let scale = doc.get(elem, "scale").and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(1.0) / self.unit();
        Some(VfxEmitter { effect, scale: scale as f32, mesh: None, started: false })
    }

    /// A light's or an effect's entity follows its edited attributes (an effect that stops or starts playing is removed or added).
    fn refresh_payload(&mut self, scene: &mut RenderScene, elem: usize) {
        let first = self.first_entity.get(elem).copied().unwrap_or(0);
        match self.tscene().type_of(elem) {
            "POINT_LIGHT_INSTANCE" if first != 0 => scene.update_payload(first, Payload::PointLight(self.point_light(elem))),
            "VFXInstance" => match (first != 0, self.vfx_emitter(elem)) {
                (true, Some(vfx)) => scene.update_payload(first, Payload::VfxEmitter(vfx)),
                (true, None) => {
                    scene.remove(first);
                    self.first_entity[elem] = 0;
                    self.entity_count[elem] = 0;
                }
                (false, Some(vfx)) if self.shown(elem) => {
                    let e = scene.add(self.layer, self.shown_matrix(elem), Payload::VfxEmitter(vfx), self.source(item_of(elem)));
                    self.first_entity[elem] = e;
                    self.entity_count[elem] = 1;
                    if !self.selectable(elem)
                        && let Some(en) = scene.find_mut(e)
                    {
                        en.locked = true;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// POSITION4.w of a building's or mesh's pieces: its `opacity` as the engine packs it (TEd hands the opacity to the renderer, which
    /// writes round(opacity * 1000) there, the opacity clamped to 0..1; 1000 is opaque). The alpha-tested G-buffer shaders multiply the
    /// diffuse alpha by floor(w) * 0.001 before the test. TEd files a building below 1 apart (render flag 0x2000), for the blended forward
    /// shaders (`ps30_alpha_blend_40` multiplies the alpha the same way), drawn by the renderer's `pass_faded`.
    fn opacity_w(&self, elem: usize) -> f32 {
        opacity_w(self.tscene().get(elem, "opacity").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0))
    }

    /// The entities of an element's model pieces (consecutive ids; empty when it has none on the scene).
    pub fn piece_entities(&self, elem: usize) -> std::ops::Range<EntityId> {
        let first = self.first_entity.get(elem).copied().unwrap_or(0);
        let n = if first == 0 { 0 } else { u64::from(self.entity_count[elem]) };
        first..first + n as EntityId
    }

    pub(crate) fn refresh_item(&mut self, scene: &mut RenderScene, elem: usize) {
        if !self.is_instance(elem) {
            return;
        }

        self.index_edited(elem);
        self.edits_seen = self.edits_seen.wrapping_add(1);
        self.refresh_payload(scene, elem);
        if self.first_entity.get(elem).is_some_and(|&f| f != 0) {
            let w = self.drawn_matrix(elem);
            let tree = self.tscene().type_of(elem) == "VEGETATION_INSTANCE";
            for k in 0..u64::from(self.entity_count[elem]) {
                let id = self.first_entity[elem] + k as EntityId;
                let part = w * self.composite_local(elem, k as usize);
                let world = self.piece_props.get(&(elem, k as usize)).map_or(part, |p| part * piece_local(p));
                scene.update_world(id, world);

                // A tree's untilted matrix moves with it.
                if tree && let Some(Payload::MeshInstance(mi)) = scene.find(id).map(|e| &e.payload) {
                    let [p5, p6, p7] = self.untilted_piece_rows(elem, k as usize);
                    let mi = MeshInstance { p5, p6, p7, ..mi.clone() };
                    scene.update_payload(id, Payload::MeshInstance(mi));
                }
            }
        }

        if let Some(s) = self.markers.slot.get(elem).copied().flatten() {
            let p = self.world_position(elem);
            let s = s as usize;
            self.markers.x[s] = p.x;
            self.markers.y[s] = p.y;
            self.markers.z[s] = p.z;
            self.dirty_type[self.idx.type_[elem] as usize] = 1;
        }

        if self.is_polygon(elem) && self.display.show_polygons && self.shown(elem) {
            self.rebuild_polygon(scene, self.layer, elem);
        }

        // A deployment zone's alliance colours its polygons.
        if self.tscene().type_of(elem) == "DeploymentZonePolygonInstanceGroup" && self.display.show_polygons {
            let kids = self.tscene().children(elem).into_iter().filter(|&c| self.is_polygon(c) && self.shown(c)).collect::<Vec<_>>();
            for c in kids {
                self.rebuild_polygon(scene, self.layer, c);
            }
        }

        if self.tscene().type_of(elem) == "SplineRiverInstance" {
            self.water_dirty = true;
        }

        // A moved building can be what a wall's end is attached to: the walls near it are laid again.
        if self.tscene().type_of(elem) == "BUILDING_INSTANCE" && self.has_walls() {
            let p = self.world_position(elem);
            self.walls_near_changed([p.x, p.z], [p.x, p.z]);
        }

        if self.is_wall(elem) {
            self.wall_changed(elem);
        }

        // A wall's or a road's generated pieces at its destruction level (a wall's made with every level for it, if not yet: then once
        // remade).
        if self.is_wall(elem) || self.is_road(elem) {
            self.sync_generated(scene, elem);
        }
    }

    /// The pieces whose properties were edited: their entities follow (the position, the visibility, the destruction level).
    /// The `destruction_level` the tile stores for a building (0, intact, when it has one level or none is written).
    /// The file of a piece at a level: `piece_model`'s, or, for a working animation's piece whose level has no animated file (the ram's
    /// broken body), the plain file of that level.
    pub(crate) fn piece_file(&self, base: &str, level: i64, levels: u32) -> String {
        let model = piece_model(base, level, levels);
        if model == base || self.files.as_deref().is_none_or(|f| f.exists(&model)) {
            return model;
        }

        super::index::plain_piece(&model)
    }

    pub(crate) fn saved_destruction_level(&self, elem: usize, levels: u32) -> i64 {
        if levels <= 1 {
            return 0;
        }

        self.tscene().get(elem, "destruction_level").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0)
    }

    /// Where piece `k` sits in its building: a Three Kingdoms composite's part placement ([`BuildingModel::locals`]), else the identity.
    pub(crate) fn composite_local(&self, elem: usize, k: usize) -> Float4x4 {
        self.model_of(elem).and_then(|m| m.locals.get(k).copied()).unwrap_or(Float4x4::IDENTITY)
    }

    /// How many destruction levels piece `k` of a building has (its own files; the building's when not known).
    fn piece_levels(&self, elem: usize, k: usize) -> u32 {
        self.model_of(elem).map_or(1, |m| m.piece_levels.get(k).copied().unwrap_or(m.levels))
    }

    pub(crate) fn flush_pieces(&mut self, scene: &mut RenderScene) {
        if self.piece_pending.is_empty() || self.scene_key != scene_key(scene) {
            return;
        }

        let pending = std::mem::take(&mut self.piece_pending);
        for &(elem, _) in &pending {
            self.columns_element_changed(elem);
            self.tech_element_changed(elem);
        }

        for (elem, k) in pending {
            let Some(first) = self.first_entity.get(elem).copied().filter(|&f| f != 0) else { continue };
            if k >= usize::from(self.entity_count[elem]) {
                continue;
            }

            let p = self.piece_props_or_building(elem, k);
            let id = first + k as EntityId;
            scene.update_world(id, self.shown_matrix(elem) * self.composite_local(elem, k) * piece_local(&p));
            let Some(base) = self.model_of(elem).and_then(|m| m.pieces.get(k)).cloned() else { continue };
            let levels = self.model_of(elem).map_or(1, |m| m.levels);
            let level = if p.destruction_level < 0 { self.saved_destruction_level(elem, levels) } else { p.destruction_level };
            let piece_levels = self.piece_levels(elem, k);
            let model = self.piece_file(&base, level, piece_levels);

            // A level going up plays the collapse (collapse.rs): the standing piece hides meanwhile. Going down is instant.
            let shown = level.clamp(0, i64::from(piece_levels.max(1)) - 1);
            let before = self.collapse_target(elem, k).or_else(|| Self::shown_level(scene, id));
            let collapses = p.visible && before.is_some_and(|b| shown > b);
            if collapses {
                self.begin_collapse(elem, k, before.unwrap_or(0), shown);
            } else {
                self.cancel_collapse(scene, elem, k);
            }

            // A collapsing piece's entity shows what the collapse says (collapse.rs).
            if self.collapse_target(elem, k).is_some() {
                scene.touch();
                continue;
            }

            if let Some(en) = scene.find_mut(id) {
                en.visible = p.visible;
                if let Payload::MeshInstance(mi) = &mut en.payload {
                    mi.model = model;
                    mi.p4[3] = opacity_w(p.opacity);
                    (mi.p6, mi.burning) = self.burn_of(elem, k, &p);
                }
            }

            scene.touch();
        }
    }

    /// The polygons' display settings changed: they are rebuilt at the next update.
    pub fn polygons_changed(&mut self) {
        self.polygons_dirty = true;
    }

    /// Show polygons changed: they are drawn or hidden at the next update, and nothing else is rebuilt.
    pub fn polygons_shown_changed(&mut self) {
        self.polygons_toggled = true;
    }

    /// The display settings changed: everything shown is rebuilt at the next update.
    pub fn display_changed(&mut self) {
        self.columns_changed();
        self.tech.dirty = true;
        self.markers_dirty = true;
        self.polygons_dirty = true;
        self.water_dirty = true;
        self.links_dirty = true;
        self.nogo_dirty = true;
    }

    pub fn display(&self) -> &super::TileDisplay {
        &self.display
    }

    pub fn display_mut(&mut self) -> &mut super::TileDisplay {
        &mut self.display
    }

    /// The game view's layers ([`TileDisplay::game_layers`](super::TileDisplay::game_layers)); a change republishes the scene, as a layer's eye does.
    pub fn set_game_layers(&mut self, scene: &mut RenderScene, layers: Option<u8>) {
        if self.display.game_layers == layers {
            return;
        }

        self.display.game_layers = layers;
        self.idx.valid = false;
        self.structure_version += 1;
        if self.scene_key == scene_key(scene) && self.terrain_entity != 0 {
            let layer = self.layer;
            self.changes.push(super::shift::ViewChange::Shown);
            self.publish_change(scene, layer);
        }
    }

    /// Per frame (the tool's update): rebuilds the marker batches when the camera moved enough or the display settings changed, and the water
    /// and links when they are stale.
    pub fn update_view(&mut self, scene: &mut RenderScene, eye: Float3) {
        wce_prof!("tile.update_view");
        scene.overlay_slots = super::index::polygon_slot_table(&self.display.polygon_look);
        if self.scene_key != scene_key(scene) {
            return;
        }

        // The non-vanilla features turned on or off: every building's shown scale, and what is placed from it.
        if std::mem::take(&mut self.building_scale_changed) {
            let layer = self.layer;
            self.publish_items(scene, layer, true);
        }

        {
            wce_prof!("tile.view.sync_terrain_layers");
            self.sync_terrain_layers();
        }
        {
            wce_prof!("tile.view.refresh_height_patches");
            self.refresh_height_patches();
        }
        {
            wce_prof!("tile.view.refresh_prefab_ground");
            self.refresh_prefab_ground();
        }
        {
            wce_prof!("tile.view.refresh_rivers");
            self.refresh_rivers();
        }
        {
            wce_prof!("tile.view.refresh_roads");
            self.refresh_roads();
        }
        {
            wce_prof!("tile.view.refresh_texture_rules");
            self.refresh_texture_rules();
        }
        {
            wce_prof!("tile.view.refresh_biomes");
            self.refresh_biomes(false);
        }
        {
            wce_prof!("tile.view.refresh_shores");
            self.refresh_shores(false);
        }

        // What the layers wrote is no edit of the history's, which is what the terrain follows otherwise.
        let painted = std::mem::take(&mut self.layers_painted);
        if std::mem::take(&mut self.layers_shown) {
            self.layers_rect = None;
            self.update_terrain(scene, false);
            self.polygons_dirty = true;
        } else if let Some(r) = self.layers_rect.take() {
            // A region of the heights (a wall's layer, a stroke taken into the layers): the polygons and walls over it.
            self.update_terrain(scene, false);
            self.ground_changed(r);
        } else if painted {
            self.update_terrain(scene, false);
        }

        {
            wce_prof!("tile.view.show_road_items");
            self.show_road_items(scene);
        }
        {
            wce_prof!("tile.view.update_building_splines");
            self.update_building_splines(scene);
        }
        {
            wce_prof!("tile.view.update_ground_cuts");
            self.update_ground_cuts(scene);
        }
        let layer = self.layer;
        if (self.water_dirty || self.water_sea != self.has_sea()) && !self.stroke_open {
            self.rebuild_water(scene, layer);
        }

        if self.links_dirty && !self.stroke_open {
            self.rebuild_links(scene, layer);
        }

        if self.nogo_dirty && !self.stroke_open {
            self.rebuild_auto_nogos(scene, layer);
        }

        if !self.stroke_open {
            self.update_contours(scene, layer);
        }

        if !self.stroke_open {
            self.update_columns(scene, layer);
            self.update_tech(scene, layer, eye);
        }

        // The blend groups view is baked again once a paint stroke ends.
        if !self.stroke_open && self.look.view == TerrainView::BlendGroups && self.project.blend.as_ref().is_some_and(BlendField::changed) {
            self.update_terrain(scene, false);
        }

        {
            wce_prof!("tile.view.update_collapses");
            self.update_collapses(scene, layer);
        }

        {
            wce_prof!("tile.view.follow_vegetation_inputs");
            self.follow_vegetation_inputs();
        }
        let generating = self.trees.job.is_some();
        {
            wce_prof!("tile.view.update_list_trees");
            self.update_list_trees(scene, layer, false);
        }

        // Not in the frame that starts the trees' generation: each copies the tile's maps for its thread.
        if self.trees.job.is_none() || generating {
            wce_prof!("tile.view.update_grass");
            self.update_grass(scene, layer, false);
        }
        {
            wce_prof!("tile.view.show_biome_items");
            self.show_biome_items(scene);
        }
        {
            wce_prof!("tile.view.show_shore_items");
            self.show_shore_items(scene);
        }

        // A type that has markers now but had none when the tile was published (buildings whose models turned out not to load) needs its
        // overlay entity.
        let types = self.idx.type_names.len();
        if self.batch_entity.len() < types {
            self.batch_entity.resize(types, 0);
        }

        for t in 0..types {
            if t + 1 < self.markers.group_begin.len()
                && self.batch_entity[t] == 0
                && self.markers.group_begin[t + 1] != self.markers.group_begin[t]
            {
                self.batch_entity[t] = scene.add(layer, Float4x4::IDENTITY, empty_marker_batch(), self.source(TERRAIN));
                self.markers_dirty = true;
            }
        }

        let mut all = self.markers_dirty;
        if !all && self.display.lod {
            let d = eye - self.lod_eye;

            // The markers pop at their draw distance by about that much.
            let hysteresis = 20.0f32.max(0.05 * self.display.veg_distance.min(self.display.decal_distance));
            if self.lod_eye.x > 1e29 {
                all = true;
            } else if dot(d, d) > hysteresis * hysteresis {
                self.lod_eye = eye;
                self.lod_wanted.clear();
                self.lod_wanted.resize(self.batch_entity.len(), true);
            }
        }

        if all {
            self.lod_eye = eye;
            for t in 0..self.batch_entity.len() {
                self.rebuild_batch(scene, t);
            }

            // The model pieces of buildings follow the type visibility.
            let sig = self.display.hidden_types.iter().fold(0u64, |sig, h| {
                sig.wrapping_mul(1_000_003)
                    .wrapping_add(h.bytes().fold(14_695_981_039_346_656_037u64, |a, c| (a ^ u64::from(c)).wrapping_mul(1_099_511_628_211)))
            });
            if sig != self.hidden_signature {
                self.hidden_signature = sig;
                self.columns_changed();
                self.tech.dirty = true;
                let building = self.idx.type_names.iter().position(|t| t == "BUILDING_INSTANCE");
                let hidden = self.display.hidden_types.contains("BUILDING_INSTANCE");
                for &e in &self.instances {
                    if Some(self.idx.type_[e] as usize) != building || self.first_entity[e] == 0 {
                        continue;
                    }

                    for k in 0..u64::from(self.entity_count[e]) {
                        if let Some(en) = scene.find_mut(self.first_entity[e] + k as EntityId) {
                            en.visible = !hidden;
                        }
                    }
                }

                scene.touch();
            }

            self.markers_dirty = false;
            self.dirty_type.fill(0);
            self.lod_wanted.clear();
        }

        self.follow_lod_eye(scene);

        // The polygon types' markers (`markers_hidden`).
        if self.polygons_toggled && crate::tk_ground::is_three_kingdoms(&self.project.dir) {
            for (dirty, name) in self.dirty_type.iter_mut().zip(&self.idx.type_names) {
                *dirty |= u8::from(is_polygon_type(name));
            }
        }

        for t in 0..self.dirty_type.len() {
            if self.dirty_type[t] != 0 {
                self.rebuild_batch(scene, t);
                self.dirty_type[t] = 0;
            }
        }

        if self.polygons_dirty || self.polygons_toggled {
            wce_prof!("tile.polygons");
            // Not just whether they are shown: the walls' previews follow too.
            let changed = std::mem::take(&mut self.polygons_dirty);
            self.polygons_toggled = false;

            // The publish just built them all.
            let published = std::mem::take(&mut self.polygons_published);
            if self.display.show_polygons && !published {
                self.polygons_touched.clear();
            }

            for e in self.instances.clone() {
                if changed && self.is_wall(e) {
                    self.wall_changed(e);
                }

                if !self.is_polygon(e) || !self.shown(e) || published {
                    continue;
                }

                if self.display.show_polygons {
                    self.rebuild_polygon_alone(scene, layer, e);
                } else if let Some(&id) = self.outline_entity.get(&e) {
                    // Hide: an empty outline.
                    scene.update_payload(id, empty_overlay());
                }
            }
        } else if !self.polygons_touched.is_empty() {
            for e in std::mem::take(&mut self.polygons_touched) {
                if self.display.show_polygons && e < self.idx.kind.len() && self.is_polygon(e) && self.shown(e) {
                    self.rebuild_polygon_alone(scene, layer, e);
                }
            }
        }

        // Only for the rebuild the publish of this frame asked for.
        self.polygons_published = false;
        {
            wce_prof!("tile.view.update_wall_previews");
            self.update_wall_previews(scene);
        }
    }

    /// A civilian shelter's target (TEd's TERRAIN_LINE_INSTANCE: where the civilians run to) in world metres: the file's point (in the
    /// shelter's parent frame, as its position), on the ground when the shelter stands on it. `None` for anything else.
    pub fn shelter_target(&self, elem: usize) -> Option<Float3> {
        let t = self;
        if t.tscene().type_of(elem) != "CivilianShelter" {
            return None;
        }

        let v = t.tscene().get(elem, "target").and_then(|v| wce_tile::ted_scene::parse_vec3(&v, "vector"))?;
        let pw = super::edits::parent_transform(t.tscene(), elem);
        let w = pw.position + pw.rotation * v;
        let u = t.unit();
        let (x, z) = ((w.x / u) as f32, (w.z / u) as f32);
        let y = if t.placement(elem) == super::Placement::Landscape { t.terrain_height(x, z) } else { (w.y / u) as f32 };
        Some(Float3::new(x, y, z))
    }

    /// Changes with the structure, an element or the terrain: what the selection's overlays are worked out again for.
    pub(crate) fn highlight_key(&self) -> u64 {
        self.structure_version ^ self.edits_seen.rotate_left(20) ^ self.terrain_version.rotate_left(40)
    }

    /// The siege overlay of the selection (`set_highlight`): a selected edge's nodes, a selected node's edges. Worked out again only when
    /// the selection, the structure, an element or the terrain changed.
    fn siege_highlight(&mut self, selected: &[usize], handle_size: f32) -> Vec<OverlayVertex> {
        let key = (selected.to_vec(), self.highlight_key(), handle_size.to_bits());
        if let Some((k, lines)) = &self.siege_lines
            && *k == key
        {
            return lines.clone();
        }

        let mut h = Overlay::default();
        let lift = |p: Float3| Float3::new(p.x, self.terrain_height(p.x, p.z) + 0.6, p.z);
        let nodes = if selected.iter().any(|&e| matches!(self.tscene().type_of(e), "SiegeAIEdgeInstance" | "SiegeAINodeInstance")) {
            self.siege_nodes()
        } else {
            vec![]
        };

        for &e in selected {
            // A siege edge: the nodes it joins, as the game joins them (the start's rectangle green, the end's blue), a red cross at an end
            // in no node (not for wall edges: see `SiegeEdgeEnds::walls`).
            if let Some(ends) = self.siege_edge_ends_among(e, &nodes) {
                for (k, colour) in [(0, overlay_colour(0.2, 1.0, 0.3, 1.0)), (1, overlay_colour(0.3, 0.6, 1.0, 1.0))] {
                    match ends.nodes[k].and_then(|n| nodes.iter().find(|x| x.0 == n)) {
                        Some((_, _, r)) => {
                            for i in 0..4 {
                                h.line(lift(r[i]), lift(r[(i + 1) % 4]), colour);
                            }

                            let c = (r[0] + r[1] + r[2] + r[3]) * 0.25;
                            h.line(lift(ends.at[k]), lift(c), colour);
                        }

                        None if ends.walls => {}
                        None => {
                            let (p, s) = (lift(ends.at[k]), handle_size * 2.0);
                            let red = overlay_colour(1.0, 0.15, 0.1, 1.0);
                            h.line(Float3::new(p.x - s, p.y, p.z - s), Float3::new(p.x + s, p.y, p.z + s), red);
                            h.line(Float3::new(p.x - s, p.y, p.z + s), Float3::new(p.x + s, p.y, p.z - s), red);
                        }
                    }
                }
            }

            // A siege node: the Streets of the edges joining it.
            if self.tscene().type_of(e) == "SiegeAINodeInstance" {
                let joined = overlay_colour(1.0, 0.85, 0.2, 1.0);
                for edge in self.tscene().find_all("SiegeAIEdgeInstance") {
                    if self.siege_edge_ends_among(edge, &nodes).is_some_and(|en| en.nodes.contains(&Some(e)))
                        && let Some(line) = self.siege_polygon_world(edge)
                    {
                        for w in line.windows(2) {
                            h.line(lift(w[0]), lift(w[1]), joined);
                        }
                    }
                }
            }
        }

        self.siege_lines = Some((key, h.lines.clone()));
        h.lines
    }

    /// A selected point light's radius handle: where it is (world metres, on the +x side of the light at its height) and the radius (the
    /// file's value, which the light is drawn with); `None` for anything else.
    pub fn light_radius_handle(&self, elem: usize) -> Option<(Float3, f32)> {
        if self.tscene().type_of(elem) != "POINT_LIGHT_INSTANCE" {
            return None;
        }

        let r = self.tscene().get(elem, "radius").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0).max(0.0);
        let p = self.world_position(elem);
        Some((Float3::new(p.x + r, p.y, p.z), r))
    }

    /// The highlight overlay (the points of a selected polygon, with `polygon_point` hot, and the active tool's overlay) and the selection
    /// outline's mask: the shapes of the selected markers (instances without meshes of their own). The renderer outlines the rest of the
    /// selection from its meshes and overlays.
    pub fn set_highlight(
        &mut self,
        scene: &mut RenderScene,
        selected: &[usize],
        polygon_point: Option<usize>,
        handle_size: f32,
        tool_overlay: &Overlay,
    ) {
        wce_prof!("tile.set_highlight");
        self.flush_pieces(scene);
        self.tech_selection(selected);
        if self.scene_key != scene_key(scene) || self.overlay_entity == 0 {
            return;
        }

        // The selected elements with meshes of their own: one pass over the scene, when the selection or the scene's structure changed.
        if self.meshed_for.0 != selected || self.meshed_for.1 != scene.structure_revision() {
            let wanted = selected.iter().map(|&e| self.source(item_of(e))).collect::<HashSet<_>>();
            self.meshed = scene
                .entities()
                .par_iter()
                .with_min_len(4096)
                .filter(|en| matches!(en.payload, Payload::MeshInstance(_)) && wanted.contains(&en.source))
                .map(|en| en.source.item)
                .collect();
            self.meshed_for = (selected.to_vec(), scene.structure_revision());
        }

        let mut h = Overlay { depth_test: false, pickable: false, own_buffer: true, ..Default::default() };
        let mut mask = Overlay { pickable: false, selection_mask: true, ..Default::default() };
        let (hot, white) = (overlay_colour(1.0, 0.9, 0.1, 1.0), overlay_colour(1.0, 1.0, 1.0, 1.0));
        for &e in selected {
            if !self.is_instance(e) {
                continue;
            }

            // A marker as it is drawn (see `rebuild_marker_batch`): a box around the point, or a cross standing on it. A polygon's outline is
            // an overlay of its own, which the renderer outlines.
            if !self.is_polygon(e) && !self.meshed.contains(&item_of(e)) {
                let p = self.world_position(e);
                let st = if self.idx.valid { self.idx.style[self.idx.type_[e] as usize] } else { style_of(self.tscene().type_of(e)) };
                let h2 = st.size * 0.5;
                let (lo_y, hi_y) = if st.cross { (p.y, p.y + st.size) } else { (p.y - h2, p.y + h2) };
                mask.box_solid(Float3::new(p.x - h2, lo_y, p.z - h2), Float3::new(p.x + h2, hi_y, p.z + h2), white);
            }

            // A civilian shelter's run to its target: a line over the ground from colour_1 at the shelter to colour_2 at the target, and the
            // target's handle (TEd drags it over the ground).
            if let Some(to) = self.shelter_target(e) {
                let from = self.world_position(e);
                let colour =
                    |k: &str, d: [f32; 4]| self.tscene().get(e, k).and_then(|v| wce_tile::properties::parse_colour(&v)).unwrap_or(d);
                let (c1, c2) = (colour("colour_1", [0.0, 1.0, 0.0, 0.8]), colour("colour_2", [1.0, 0.0, 0.0, 0.8]));
                let landscape = self.placement(e) == super::Placement::Landscape;
                let at = |f: f32| {
                    let p = from + (to - from) * f;
                    Float3::new(p.x, if landscape { self.terrain_height(p.x, p.z) } else { p.y } + 0.3, p.z)
                };

                const STEPS: usize = 32;
                for k in 0..STEPS {
                    let (f0, f1) = (k as f32 / STEPS as f32, (k + 1) as f32 / STEPS as f32);
                    let m = (f0 + f1) * 0.5;
                    let c: [f32; 4] = std::array::from_fn(|i| c1[i] + (c2[i] - c1[i]) * m);
                    h.line(at(f0), at(f1), overlay_colour(c[0], c[1], c[2], c[3].max(0.5)));
                }

                let k = Float3::new(to.x, to.y + 0.3, to.z);
                let (col, s) = (if polygon_point == Some(SHELTER_TARGET_HANDLE) { hot } else { white }, handle_size);
                h.line(Float3::new(k.x - s, k.y, k.z), Float3::new(k.x + s, k.y, k.z), col);
                h.line(Float3::new(k.x, k.y, k.z - s), Float3::new(k.x, k.y, k.z + s), col);
                h.line(k, Float3::new(k.x, k.y + s * 1.5, k.z), col);
            }

            // A point light's radius handle, on the +x side of its reach (the renderer draws the reach of a selected light).
            if let Some((c, r)) = self.light_radius_handle(e).map(|(h, r)| (Float3::new(h.x - r, h.y, h.z), r)) {
                let reach = overlay_colour(1.0, 0.85, 0.4, 0.8);
                let k = Float3::new(c.x + r, c.y, c.z);
                let (col, s) = (if polygon_point == Some(LIGHT_RADIUS_HANDLE) { hot } else { white }, handle_size * 0.8);
                h.line(c, k, reach);
                for (a, b) in [((-s, 0.0), (0.0, -s)), ((0.0, -s), (s, 0.0)), ((s, 0.0), (0.0, s)), ((0.0, s), (-s, 0.0))] {
                    h.line(Float3::new(k.x + a.0, k.y + a.1, k.z), Float3::new(k.x + b.0, k.y + b.1, k.z), col);
                    h.line(Float3::new(k.x + a.0, k.y, k.z + a.1), Float3::new(k.x + b.0, k.y, k.z + b.1), col);
                }
            }

            if self.is_polygon(e) {
                for (i, q) in self.polygon_display_points(e).into_iter().enumerate() {
                    let (c, r) = (if Some(i) == polygon_point { hot } else { white }, handle_size);
                    h.line(Float3::new(q.x - r, q.y + 0.4, q.z), Float3::new(q.x + r, q.y + 0.4, q.z), c);
                    h.line(Float3::new(q.x, q.y + 0.4, q.z - r), Float3::new(q.x, q.y + 0.4, q.z + r), c);
                    h.line(q, Float3::new(q.x, q.y + r * 1.5, q.z), c);
                }

                // A spline's handles: a line from the point, a small diamond at the end.
                if wce_tile::splines::has_handles(self.tscene().type_of(e)) {
                    let points = self.polygon_display_points(e);
                    let handle = overlay_colour(0.4, 0.8, 1.0, 1.0);
                    for (q, (hin, hout)) in points.into_iter().zip(self.spline_world_handles(e)) {
                        for k in [hin, hout].into_iter().flatten() {
                            let (q, k) = (Float3::new(q.x, q.y + 0.4, q.z), Float3::new(k.x, q.y + 0.4, k.z));
                            let r = handle_size * 0.6;
                            h.line(q, k, handle);
                            h.line(Float3::new(k.x - r, k.y, k.z), Float3::new(k.x, k.y, k.z - r), handle);
                            h.line(Float3::new(k.x, k.y, k.z - r), Float3::new(k.x + r, k.y, k.z), handle);
                            h.line(Float3::new(k.x + r, k.y, k.z), Float3::new(k.x, k.y, k.z + r), handle);
                            h.line(Float3::new(k.x, k.y, k.z + r), Float3::new(k.x - r, k.y, k.z), handle);
                        }
                    }
                }

                // A river's width handles: across its water at each point, a square on either edge (dragged across, its width there).
                let width = overlay_colour(1.0, 0.55, 0.2, 1.0);
                for (q, a, b) in self.river_width_handles(e) {
                    let lift = |k: Float3| Float3::new(k.x, q.y + 0.4, k.z);
                    h.line(lift(a), lift(b), overlay_colour(1.0, 0.55, 0.2, 0.45));
                    for k in [lift(a), lift(b)] {
                        let r = handle_size * 0.5;
                        h.line(Float3::new(k.x - r, k.y, k.z - r), Float3::new(k.x + r, k.y, k.z - r), width);
                        h.line(Float3::new(k.x + r, k.y, k.z - r), Float3::new(k.x + r, k.y, k.z + r), width);
                        h.line(Float3::new(k.x + r, k.y, k.z + r), Float3::new(k.x - r, k.y, k.z + r), width);
                        h.line(Float3::new(k.x - r, k.y, k.z + r), Float3::new(k.x - r, k.y, k.z - r), width);
                    }
                }
            }
        }

        let siege = self.siege_highlight(selected, handle_size);
        h.lines.extend(siege);
        let links = self.capture_lines(selected);
        h.lines.extend(links);
        h.lines.extend_from_slice(&tool_overlay.lines);
        h.triangles.extend_from_slice(&tool_overlay.triangles);
        h.surface.extend_from_slice(&tool_overlay.surface);

        // Only what changed goes to the scene; the structure revision this moves does not make the meshed elements be looked up again.
        let (mask, h) = (self.shown_overlay(mask), self.shown_overlay(h));
        let current = self.meshed_for.1 == scene.structure_revision();
        if self.mask_entity != 0 && !self.last_mask.as_ref().is_some_and(|l| bits_equal(&l.triangles, &mask.triangles)) {
            self.last_mask = Some(mask.clone());
            scene.update_payload(self.mask_entity, Payload::Overlay(mask));
        }

        let same = |l: &Overlay| bits_equal(&l.lines, &h.lines) && bits_equal(&l.triangles, &h.triangles) && l.surface == h.surface;
        if !self.last_highlight.as_ref().is_some_and(same) {
            self.last_highlight = Some(h.clone());
            scene.update_payload(self.overlay_entity, Payload::Overlay(h));
        }

        if current {
            self.meshed_for.1 = scene.structure_revision();
        }
    }

    // ---- descriptions

    pub(crate) fn describe(&self, item: SourceRef) -> String {
        if let Some((e, k)) = piece_of(item.item) {
            return format!("building piece {k} of '{}'", self.tscene().name(e));
        }

        let Some(e) = elem_of(item.item) else { return "Terrain".to_owned() };
        if e >= self.tscene().doc().elements().len() {
            return String::new();
        }

        let n = self.tscene().name(e);
        format!("{}{}", self.tscene().type_of(e), if n.is_empty() { String::new() } else { format!("  '{n}'") })
    }

    /// The gizmo's pivot (no scale); a hidden or locked item has none. A group (a prefab's copy, TEd's instance group) has one: it moves
    /// with everything in it (`set_local`).
    pub(crate) fn item_transform(&self, item: SourceRef) -> Option<Float4x4> {
        if item.doc != self.id {
            return None;
        }

        // An element the scene no longer has: an undo of a structural edit shrank it, and the selection it leaves is only put in place by
        // the tool's next update (the viewport draws once with the old one in between).
        let e = elem_of(item.item).filter(|&e| e < self.tscene().doc().elements().len())?;
        let group = matches!(self.tscene().type_of(e), "UserInstanceGroup" | "INSTANCE_GROUP") && self.tscene().position(e).is_some();
        if !(self.is_instance(e) || group) || !self.shown(e) || !self.selectable(e) {
            return None;
        }

        Some(matrix_of(&world_transform(self.tscene(), e), self.unit(), None))
    }

    /// The world frame of the item's parent (its group, prefab or layer; the world for the top level), in `item_transform`'s space: the
    /// axes of local coordinates.
    pub(crate) fn item_parent_transform(&self, item: SourceRef) -> Option<Float4x4> {
        self.item_transform(item)?;
        let e = elem_of(item.item)?;
        Some(matrix_of(&super::edits::parent_transform(self.tscene(), e), self.unit(), None))
    }

    /// World positions of the points of a polygon.
    /// A spline's curve in the world (metres), sampled.
    pub fn spline_world_curve(&self, elem: usize) -> Vec<Float3> {
        let pts = wce_tile::splines::read(self.tscene(), elem);
        let closed = self.tscene().get(elem, "closed").is_some_and(|v| v == "1");
        self.local_to_world(elem, &wce_tile::splines::curve(&pts, closed, 16))
    }

    /// The segments of a polygon or a spline in the world (metres), each from its point to the next, sampled along its curve (a polygon's
    /// straight; a spline's Bezier, by its handles).
    pub fn spline_world_segments(&self, elem: usize) -> Vec<Vec<Float3>> {
        let sc = self.tscene();
        if wce_tile::splines::has_handles(sc.type_of(elem)) {
            let pts = wce_tile::splines::read(sc, elem);
            let closed = wce_tile::splines::is_spline(sc.type_of(elem)) && sc.get(elem, "closed").is_some_and(|v| v == "1");
            let n = pts.len();
            let count = if closed && n > 2 { n } else { n.saturating_sub(1) };
            return (0..count)
                .map(|i| {
                    let (a, b) = (&pts[i], &pts[(i + 1) % n]);
                    let local = (0..=16)
                        .map(|k| wce_tile::splines::bezier(a.position, a.control_out, b.control_in, b.position, f64::from(k) / 16.0))
                        .collect::<Vec<_>>();
                    self.local_to_world(elem, &local)
                })
                .collect();
        }

        let pts = self.polygon_world_points(elem);
        let closed = sc.get(elem, "polygon_closed").is_none_or(|v| v != "0");
        let n = pts.len();
        let count = if closed && n > 2 { n } else { n.saturating_sub(1) };
        (0..count).map(|i| vec![pts[i], pts[(i + 1) % n]]).collect()
    }

    /// A wall's centre line in the world (metres), as the wall is laid (`wce_walls::solver::centre_line_marked`), on the ground.
    pub(super) fn wall_world_curve(&self, elem: usize) -> Vec<Float3> {
        let (points, sharp) = wce_walls::scene::wall_points(self.tscene(), elem);
        let handles = wce_walls::scene::wall_handles(self.tscene(), elem);
        let u = self.unit();
        let fold = wce_walls::scene::wall_profile(self.tscene(), elem).map_or(0.0, wce_walls::profile::Profile::fold_radius);
        let (line, _) = wce_walls::solver::centre_line_marked(&points, &sharp, &handles, fold);
        line.iter()
            .step_by(4)
            .chain(line.last())
            .map(|(p, _)| {
                let (x, z) = ((p[0] / u) as f32, (p[1] / u) as f32);
                Float3::new(x, self.terrain_height(x, z), z)
            })
            .collect()
    }

    /// A spline's handles in the world (metres): each point's `controlIn` and `controlOut`, `None` where no segment uses it.
    pub fn spline_world_handles(&self, elem: usize) -> Vec<(Option<Float3>, Option<Float3>)> {
        let pts = wce_tile::splines::read(self.tscene(), elem);
        let n = pts.len();
        let ins = self.local_to_world(elem, &pts.iter().map(|p| p.control_in).collect::<Vec<_>>());
        let outs = self.local_to_world(elem, &pts.iter().map(|p| p.control_out).collect::<Vec<_>>());
        (0..n).map(|i| ((i > 0).then(|| ins[i]), (i + 1 < n).then(|| outs[i]))).collect()
    }

    fn local_to_world(&self, elem: usize, local: &[Double3]) -> Vec<Float3> {
        let w = world_transform(self.tscene(), elem);
        let u = self.unit();
        local
            .iter()
            .map(|&v| {
                let p = w.position + w.rotation * v;
                Float3::new((p.x / u) as f32, (p.y / u) as f32, (p.z / u) as f32)
            })
            .collect()
    }

    pub fn polygon_world_points(&self, elem: usize) -> Vec<Float3> {
        let w = world_transform(self.tscene(), elem);
        let u = self.unit();
        self.tscene()
            .polygon_points(elem)
            .into_iter()
            .filter_map(|p| self.tscene().point_position(p))
            .map(|v| {
                let p = w.position + w.rotation * v;
                Float3::new((p.x / u) as f32, (p.y / u) as f32, (p.z / u) as f32)
            })
            .collect()
    }

    /// A summary of what the document shows (the debug panel).
    pub fn diagnostics(&self, scene: Option<&RenderScene>) -> String {
        let p = &self.project;
        let (w, h) = p.height.as_ref().map_or((0, 0), |h| (h.width(), h.height()));
        let mut d = format!("tile {}\n", self.title());
        d += &format!(
            "instances {}, markers {}, building models {} of {} keys\n",
            self.instances.len(),
            self.markers.elem.len(),
            self.models.len() - self.fallbacks.len(),
            self.models.len()
        );

        d += &format!("terrain {w} x {h} px, stride {}, border {} m\n", self.terrain_stride, p.border_m() as i32);
        d += &self.load_info;
        d += "\n";
        if let Some(scene) = scene.filter(|s| scene_key(s) == self.scene_key) {
            for (t, &id) in self.batch_entity.iter().enumerate() {
                if let Some(Payload::Overlay(o)) = (id != 0).then(|| scene.find(id)).flatten().map(|e| &e.payload) {
                    let count = self.markers.group_begin[t + 1] - self.markers.group_begin[t];
                    d += &format!("markers of {}: {count}, drawn as {} line vertices\n", self.idx.type_names[t], o.lines.len());
                }
            }
        }

        for k in &self.fallbacks {
            d += &format!("no model: {k}\n");
        }

        d
    }

    /// How many building keys each instance type has, for tests.
    pub fn models(&self) -> &BTreeMap<String, super::BuildingModel> {
        &self.models
    }
}

/// Whether a type is one of the polygons' (`TileDisplay::show_polygons`).
fn is_polygon_type(name: &str) -> bool {
    name.contains("POLYGON") || name.contains("Polygon") || name.contains("Zone") || name == "AISeparatorInstance"
}

#[cfg(test)]
mod tests {
    use super::piece_model;

    #[test]
    fn light_phase_steps_the_generator() {
        let mut state = 0x1234_4321u32;
        for n in 0..2000 {
            state = state.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
            assert_eq!(super::light_phase(n), (state >> 16) as f32 * 1.525_902_2e-5, "light {n}");
        }
    }

    #[test]
    fn level_zero_is_the_intact_piece() {
        let base = "rigidmodels/buildings/house/house_piece01_destruct01.rigid_model_v2";
        assert_eq!(piece_model(base, -1, 3), base);
        assert_eq!(piece_model(base, 0, 3), base, "level 0 of 3");
        assert_eq!(piece_model(base, 1, 3), base.replace("destruct01", "destruct02"));
        assert_eq!(piece_model(base, 2, 3), base.replace("destruct01", "destruct03"));
        assert_eq!(piece_model(base, 5, 3), base.replace("destruct01", "destruct03"), "clamped to the last level");
        assert_eq!(piece_model(base, 1, 1), base, "one level: only the intact piece");
    }
}

/// The phase of the n-th light (from 0) of a map's point_light_marker.markers (fn 0x10407e90): the game's generator seeded with
/// 0x12344321, stepped once per light (state * 0x343fd + 0x269ec3), (state >> 16) * (1 / 65535) radians.
pub(crate) fn light_phase(n: u32) -> f32 {
    // n + 1 steps: the affine step's power by squaring.
    let (mut a, mut c) = (1u32, 0u32);
    let (mut ba, mut bc) = (0x343fdu32, 0x269ec3u32);
    let mut k = n + 1;
    while k != 0 {
        if k & 1 != 0 {
            (a, c) = (ba.wrapping_mul(a), ba.wrapping_mul(c).wrapping_add(bc));
        }

        (ba, bc) = (ba.wrapping_mul(ba), ba.wrapping_mul(bc).wrapping_add(bc));
        k >>= 1;
    }

    let state = a.wrapping_mul(0x1234_4321).wrapping_add(c);
    (state >> 16) as f32 * 1.525_902_2e-5
}
