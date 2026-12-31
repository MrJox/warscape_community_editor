//! Wall bridging columns: what a wall shows at its ends when it is damaged, so that the standing neighbour's cut is covered.
//!
//! A building's `<key>_tech.cs2.parsed` (its logic file) lists per piece the destruction states (`piece01_destruct01`, ...), and a state
//! can attach other buildings: `file_refs` whose key is `<state>_file:<building>` with a transform in the piece's frame. The walls use it
//! for their bridging columns: `roman_fort_straight`'s rubble (`piece01_destruct03`) attaches `roman_fort_bridgingcolumn_right` at x = -10
//! and `roman_fort_bridgingcolumn_left` at x = +10, its two ends. A column is a building of its own, standing (`destruct01`) or broken
//! (`destruct02`).
//!
//! The rule (the user's description of the game): a damaged wall shows its columns, so a pillar stands between it and an intact
//! neighbour; once both walls on either side of a joint are destroyed, the pillar between them is destroyed too.
//! Here two walls are neighbours at a joint when both attach a column there (their columns within 0.5 m of each other): every column
//! of such a joint is drawn broken, a column alone stands. The engine pairs differently (docs/re/buildings.md, Linux
//! `BUILDING_PIECE::auxiliary_linked_destruction`): only the building's `m_next` / `m_previous` neighbours, and an attached building
//! of each whose boxes meet (scaled by 1.1) on the line between the two pieces' centres; a column alone stands there too. Nothing the
//! editor reads (nor any data: the building list has no link) sets `m_next` / `m_previous`; in Attila nothing found sets them at all
//! (null in `BUILDING`'s constructor, `MANAGER::create_walls_and_fields` empty), yet in game the column between two destroyed neighbouring
//! walls breaks (checked 2026-12-08), so something untraced links them. The positional rule stays: it gives what the game shows. The two
//! broken columns of a joint are halves of one: barbarian_fort_bridgingcolumn_left's broken state is only a trench of disturbed soil
//! (a terrain blend mesh), the _right one's holds the splintered posts and the rubble; drawing only one of them left a hole at the
//! joint.
//!
//! The same mechanism attaches other buildings too: the walls' `torch_sconce` torches (on their intact states), drawn the same way.
//!
//! The columns follow the walls live: their placement is recomputed when the walls' transforms, levels or visibility change.
//!
//! The effects of the pieces, on the buildings' own pieces and on what they attach, are placed the same way, from two places:
//! - the `vfx_emitters` of the piece's destruct in its logic file, always: no shipped file has any, but mods can, and they play in game;
//! - its `.meta` (wce_formats::anim_meta: `<piece file>.meta`), but for Attila, which drops those effects when it loads a standing piece
//!   (docs/re/buildings.md, "What gates a piece's effects"). Shown: the untagged effects that loop (not the `destruction_vfx_*` bursts a
//!   piece plays once when it reaches its level), and the `ip_fire` ones while the building burns (its `burn` property).
//!
//! A burning piece also plays `burning_entity` over its whole mesh: the engine's fire on a burning entity (flames, smoke,
//! embers and a light, from the piece's triangles; empire.retail.dll fn 0x104bb1e0 attaches it, its emitters emit from the entity's mesh,
//! `AllowEmitFromMesh`), whatever its `.meta` holds. The fire preview (fire.rs) plays the later stages the same way: the collapse and the
//! aftermath. The capture smoke and the timed fires belong to battle events and are not shown.
//! ASSUMPTION: an effect's `scale` is applied like a placed VFXInstance's; its bone (`node_index`) and its string flag (`is_tracking`)
//! are not used.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use rpfm_lib::files::bmd::common::{Matrix, Transform4x4};
use rpfm_lib::files::cs2_parsed::{Cs2Parsed, Vfx};
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use wce_formats::anim_meta::{MetaEffect, meta_effects};
use wce_foundation::math::{Float3, Float4x4, translation};
use wce_foundation::{log, wce_prof};
use wce_scene::render_scene::{EntityId, LayerId, MeshInstance, Payload, RenderScene, VfxEmitter};

use super::index::{copied_piece, destruct_number, folder_named_pieces, piece_copy, static_piece, unnamed_piece};
use super::view::{piece_local, piece_model};
use super::{Tile, item_of};

/// Two columns closer than this (metres) are the same joint.
const JOINT_TOLERANCE_M: f32 = 0.5;

/// A column a destruction state attaches: the building and its transform in the piece's frame (metres).
#[derive(Clone, Debug)]
struct ColumnRef {
    key: String,
    local: Float4x4,
}

/// A building's attached columns: piece name (`piece01`) -> per destruction index, the columns.
type Columns = HashMap<String, Vec<Vec<ColumnRef>>>;

/// A column building's standing piece files and their level counts.
#[derive(Clone, Debug, Default)]
struct ColumnModel {
    pieces: Vec<(String, u32)>,
}

pub(crate) struct ColumnState {
    /// Something they depend on changed (a building's transform, attributes, pieces or models, the shown types): placed again at the next
    /// update. Walking every building each frame cost ~20 ms on a city.
    pub(crate) dirty: bool,

    /// More than the buildings in `changed`: every building's are gathered again.
    pub(crate) gather: bool,

    /// The buildings that place something, in the tile's order, as last gathered.
    list: Vec<(usize, Arc<(BuildingPlaced, u64)>)>,

    /// Building key -> what its logic file gives (None: no logic file, or nothing of this in it).
    logic: HashMap<String, Option<Arc<Logic>>>,
    models: HashMap<String, Option<Arc<ColumnModel>>>,

    /// Piece file -> the effects of its `.meta` (None: no file, or nothing shown in it).
    metas: HashMap<String, Option<Arc<Vec<MetaEffect>>>>,

    /// Building key -> whether it attaches or plays anything (a building without either is skipped every frame).
    relevant: HashMap<String, bool>,

    /// The entities placed for each building (its columns and effects) and what they show (a hash): kept while that does not change.
    by_elem: HashMap<usize, (u64, Vec<EntityId>)>,

    /// What the entities were built from.
    signature: u64,

    /// Each building's columns and pieces with effects (`building_placed`), and the buildings changed since (moved, edited): only those
    /// are walked again, not the whole city (2 ms a frame while a building was dragged). `dirty` forgets them all.
    placed: HashMap<usize, Arc<(BuildingPlaced, u64)>>,
    changed: HashSet<usize>,
}

/// One step of the hashes of what the buildings show: not of the element's number (an insert renumbers the buildings, what they show
/// stays).
fn show_hash(h: u64, w: &Float4x4, key: &str) -> u64 {
    let h = w.m.iter().flatten().fold(h, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(1_099_511_628_211));
    key.bytes().fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211))
}

/// A hash of what one building shows (its columns and pieces), kept with them: an edit's look at all the buildings folds these instead
/// of hashing every column and piece of the tile again (2.5 ms after each edit on wildmen_city_a/medium).
fn placed_hash(p: &BuildingPlaced) -> u64 {
    let h = p.0.iter().fold(p.0.len() as u64, |h, (w, key, _)| show_hash(h, w, key));
    p.1.iter().fold(h ^ p.1.len() as u64, |h, (w, file, _, stage)| show_hash(h ^ u64::from(*stage), w, file))
}

/// What a building shows (`update_columns`): a hash of it, its columns (world matrix, column key, broken or standing) and its pieces.
type Shows = (u64, Vec<(Float4x4, String, i64)>, Vec<PlacedPiece>);

/// A building's columns (world matrix, column key, owning element) and its pieces (`PlacedPiece`).
type BuildingPlaced = (Vec<(Float4x4, String, usize)>, Vec<PlacedPiece>);

impl Default for ColumnState {
    fn default() -> Self {
        Self {
            dirty: true,
            gather: true,
            list: vec![],
            logic: HashMap::new(),
            models: HashMap::new(),
            metas: HashMap::new(),
            relevant: HashMap::new(),
            by_elem: HashMap::new(),
            signature: 0,
            placed: HashMap::new(),
            changed: HashSet::new(),
        }
    }
}

/// What the editor takes from a logic file: the buildings attached, and the effects its destructs always play, by destruct name.
#[derive(Default)]
struct Logic {
    columns: Columns,
    emitters: HashMap<String, Arc<Vec<MetaEffect>>>,
}

/// The effect a key of `vfx_emitters` plays: the key without its first three `_` tokens and its last (docs/re/buildings.md).
fn emitter_effect(key: &str) -> Option<&str> {
    Some(key.splitn(4, '_').nth(3)?.rsplit_once('_')?.0)
}

/// A row-vector transform of the logic file (translation in m30..m32) as the editor's column-vector matrix.
pub(super) fn matrix_of(t: &Transform4x4) -> Float4x4 {
    let rows = [
        [t.m00(), t.m01(), t.m02(), t.m03()],
        [t.m10(), t.m11(), t.m12(), t.m13()],
        [t.m20(), t.m21(), t.m22(), t.m23()],
        [t.m30(), t.m31(), t.m32(), t.m33()],
    ];
    let mut m = Float4x4::IDENTITY;
    for (r, row) in rows.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            m.m[c][r] = v;
        }
    }

    m
}

/// An entry of `vfx_emitters` as an effect, untagged. The game takes a place and an up from its matrix, and turns the effect only if that
/// tilts it a lot; these all stand up, so only the place is read.
fn vfx_emitter(vfx: &Vfx) -> Option<MetaEffect> {
    let effect = emitter_effect(vfx.key())?.to_owned();
    let m = matrix_of(vfx.matrix_1()).m;
    Some(MetaEffect {
        tag: String::new(),
        effect,
        start: 0.0,
        end: 0.0,
        position: [m[0][3], m[1][3], m[2][3]],
        rotation: [0.0, 0.0, 0.0, 1.0],
        bone: -1,
        scale: 1.0,
        volume: None,
    })
}

/// What the editor takes from a logic file.
fn parse_logic(bytes: &[u8]) -> Result<Logic, String> {
    let parsed = Cs2Parsed::decode(&mut Cursor::new(bytes), &Some(DecodeableExtraData::default())).map_err(|e| e.to_string())?;
    let mut out = Logic::default();
    for piece in parsed.pieces() {
        let mut states: Vec<Vec<ColumnRef>> = vec![];
        for d in piece.destructs() {
            let index = *d.index() as usize;
            if states.len() <= index {
                states.resize(index + 1, vec![]);
            }

            for f in d.file_refs() {
                let Some((_, building)) = f.key().split_once("_file:") else { continue };
                states[index].push(ColumnRef { key: building.to_lowercase(), local: matrix_of(f.transform()) });
            }

            let emitters = d.vfx_emitters().iter().filter_map(vfx_emitter).collect::<Vec<_>>();
            if !emitters.is_empty() {
                out.emitters.insert(d.name().to_lowercase(), Arc::new(emitters));
            }
        }

        if states.iter().any(|s| !s.is_empty()) {
            out.columns.insert(piece.name().to_lowercase(), states);
        }
    }

    Ok(out)
}

/// A placed piece whose effects play: its world matrix, its file, the element and its fire stage (0: none; 1: the flames, a `burn` or
/// the first stage of the fire preview; 2: the preview's collapse and aftermath, fire.rs).
type PlacedPiece = (Float4x4, String, usize, u8);

/// Whether an effect of a `.meta` plays on a standing piece, where the game reads them (see the module notes).
pub(super) fn shown_effect(e: &MetaEffect, burning: bool) -> bool {
    match e.tag.as_str() {
        "" => e.volume.is_none() && !e.effect.starts_with("destruction_vfx"),
        "ip_fire" => burning,
        _ => false,
    }
}

/// A rotation quaternion (x y z w) as a matrix.
pub(crate) fn quat_matrix(q: [f32; 4]) -> Float4x4 {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt().max(1e-6);
    let [x, y, z, w] = q.map(|v| v / len);
    let mut m = Float4x4::IDENTITY;
    m.m[0] = [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), 0.0];
    m.m[1] = [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), 0.0];
    m.m[2] = [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y), 0.0];
    m
}

/// The piece name (`piece01`) of a piece file.
pub(super) fn piece_name(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    let at = file.find("_piece")?;
    let rest = &file[at + 1..];
    let end = rest.find('_').unwrap_or(rest.len());
    Some(rest[..end].to_owned())
}

/// The destruct (`piece01_destruct02`) of a piece file.
fn destruct_name(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    let rest = &file[file.find("_piece")? + 1..];
    let digits = rest.find("_destruct")? + "_destruct".len();
    let end = rest[digits..].find(|c: char| !c.is_ascii_digit()).map_or(rest.len(), |n| digits + n);
    Some(rest[..end].to_lowercase())
}

impl Tile {
    /// Whether the game plays the effects of a standing piece's `.meta`: Attila does not (see the module notes).
    pub(super) fn meta_effects_play(&self) -> bool {
        self.files.as_deref().and_then(|f| f.game()).is_some_and(|g| g.key != wce_foundation::game::GameProfile::ATTILA.key)
    }

    /// The effects a piece file's destruct has in its building's logic file.
    pub(super) fn logic_emitters(&mut self, file: &str) -> Option<Arc<Vec<MetaEffect>>> {
        let key = file.strip_prefix("rigidmodels/buildings/")?.split('/').next()?;
        self.building_logic(key)?.emitters.get(&destruct_name(file)?).cloned()
    }

    fn building_logic(&mut self, key: &str) -> Option<Arc<Logic>> {
        if let Some(c) = self.columns.logic.get(key) {
            return c.clone();
        }

        let path = format!("rigidmodels/buildings/{key}/{key}_tech.cs2.parsed");
        let found =
            self.files.as_deref().filter(|f| f.exists(&path)).and_then(|f| f.read(&path).ok()).and_then(|bytes| {
                match parse_logic(&bytes) {
                    Ok(l) => (!l.columns.is_empty() || !l.emitters.is_empty()).then(|| Arc::new(l)),
                    Err(error) => {
                        log::warn(format!("{path}: {error} (its bridging columns are not drawn)"));
                        None
                    }
                }
            });

        self.columns.logic.insert(key.to_owned(), found.clone());
        found
    }

    /// The effects of a piece file that can show (cached).
    fn piece_effects(&mut self, file: &str) -> Option<Arc<Vec<MetaEffect>>> {
        if let Some(m) = self.columns.metas.get(file) {
            return m.clone();
        }

        let path = format!("{}.meta", file.strip_suffix(".rigid_model_v2").unwrap_or(file));
        let read = self.files.as_deref().filter(|f| self.meta_effects_play() && f.exists(&path)).and_then(|f| f.read(&path).ok());
        let mut effects = read.map_or(vec![], |bytes| match meta_effects(&bytes) {
            Some(e) => e.into_iter().filter(|e| shown_effect(e, true)).collect(),
            None => {
                log::warn(format!("{path}: an entry this does not read (its effects are not shown)"));
                vec![]
            }
        });

        effects.extend(self.logic_emitters(file).iter().flat_map(|e| e.iter()).cloned());
        let found = (!effects.is_empty()).then(|| Arc::new(effects));
        self.columns.metas.insert(file.to_owned(), found.clone());
        found
    }

    /// Whether a building attaches columns or has pieces with effects.
    fn relevant_building(&mut self, key: &str) -> bool {
        if let Some(&r) = self.columns.relevant.get(key) {
            return r;
        }

        let metas = self
            .files
            .as_deref()
            .is_some_and(|f| f.list(&format!("rigidmodels/buildings/{key}/"), ".meta").iter().any(|p| !p.ends_with("_anim.meta")));
        let r = metas || self.building_logic(key).is_some();
        self.columns.relevant.insert(key.to_owned(), r);
        r
    }

    fn column_model(&mut self, key: &str) -> Option<Arc<ColumnModel>> {
        if let Some(m) = self.columns.models.get(key) {
            return m.clone();
        }

        let found = self.files.as_deref().and_then(|files| {
            let prefix = format!("rigidmodels/buildings/{key}/");
            let named = folder_named_pieces(&prefix, |l| files.read(l).ok());
            let mut paths = files.list(&prefix, ".rigid_model_v2");
            paths.retain(|p| !unnamed_piece(p, named.as_ref()));
            let mut pieces = vec![];
            for p in &paths {
                let file = &p[p.rfind('/').map_or(0, |s| s + 1)..];
                if !static_piece(file) || !file.contains("destruct01") || piece_copy(p, |q| paths.iter().any(|x| x == q)) {
                    continue;
                }

                let stem = &file[..file.find("destruct01").unwrap_or(0)];
                let levels = paths
                    .iter()
                    .filter(|q| q.contains(stem) && static_piece(q) && copied_piece(q).is_none())
                    .map(|q| destruct_number(q))
                    .max()
                    .unwrap_or(1);
                pieces.push((p.clone(), levels));
            }

            (!pieces.is_empty()).then(|| Arc::new(ColumnModel { pieces }))
        });

        if found.is_none() {
            log::warn(format!("bridging column {key}: no model (not drawn)"));
        }

        self.columns.models.insert(key.to_owned(), found.clone());
        found
    }

    /// Every column the shown walls attach at their current levels: (world matrix, column key, owning element); and every shown piece of the
    /// buildings that have effects.
    fn placed_columns(&mut self) -> Vec<(usize, Arc<(BuildingPlaced, u64)>)> {
        if self.display.hidden_types.contains("BUILDING_INSTANCE") {
            return vec![];
        }

        // Only buildings attach anything: the others are skipped by the index's types (a lookup in `placed` for each of western_city_a's
        // 94 000 instances took 7 ms at each step of a building's drag).
        let building = self.idx.valid.then(|| self.idx.type_names.iter().position(|t| t == "BUILDING_INSTANCE")).flatten();
        let mut out = vec![];
        for i in 0..self.instances.len() {
            let e = self.instances[i];
            if building.is_some_and(|b| self.idx.type_.get(e).is_none_or(|&t| t as usize != b)) {
                continue;
            }

            let placed = match self.columns.placed.get(&e) {
                Some(p) => p.clone(),
                None => {
                    let p = self.building_placed(e);
                    let h = placed_hash(&p);
                    let p = Arc::new((p, h));
                    self.columns.placed.insert(e, p.clone());
                    p
                }
            };

            if !placed.0.0.is_empty() || !placed.0.1.is_empty() {
                out.push((e, placed));
            }
        }

        out
    }

    /// Something every building's columns depend on changed (the models, the shown types, the display): all walked again.
    pub(crate) fn columns_changed(&mut self) {
        self.columns.dirty = true;
        self.columns.gather = true;
        self.columns.placed.clear();
    }

    /// An element moved or was edited: a building's columns are walked again; anything else (a group, a layer: what is in it moved too)
    /// has every building's walked again.
    pub(crate) fn columns_element_changed(&mut self, elem: usize) {
        self.columns.dirty = true;
        if elem < self.tscene().doc().elements().len() && self.tscene().type_of(elem) == "BUILDING_INSTANCE" {
            self.columns.changed.insert(elem);
        } else if !self.is_instance(elem) {
            self.columns.gather = true;
            self.columns.placed.clear();
        }
    }

    /// One instance's columns and pieces with effects (nothing for what is not a shown building that attaches or plays anything).
    fn building_placed(&mut self, e: usize) -> BuildingPlaced {
        let (mut out, mut pieces) = (vec![], vec![]);
        {
            if self.tscene().type_of(e) != "BUILDING_INSTANCE" || !self.shown(e) {
                return (out, pieces);
            }

            let Some(m) = self.model_of(e).filter(|m| m.ok).cloned() else { return (out, pieces) };
            let Some(key) = self.tscene().get(e, "key").map(|k| k.to_lowercase()) else { return (out, pieces) };
            let burns = self.tscene().get(e, "burn").is_some_and(|v| v.trim() == "true");
            let piece_burns = (0..m.pieces.len()).any(|k| self.piece_props(e, k).is_some_and(|p| p.burn));
            let previewed = self.fire_time(e).is_some();
            if !burns && !piece_burns && !previewed && !self.relevant_building(&key) {
                return (out, pieces);
            }

            let logic = self.building_logic(&key);
            let saved = self.saved_destruction_level(e, m.levels);
            let world = self.world_matrix(e);
            for (k, piece) in m.pieces.iter().enumerate() {
                let props = self.piece_props(e, k).cloned();
                if props.as_ref().is_some_and(|p| !p.visible) {
                    continue;
                }

                let level = props.as_ref().map_or(saved, |p| if p.destruction_level < 0 { saved } else { p.destruction_level });
                let levels = m.piece_levels.get(k).copied().unwrap_or(m.levels).max(1);
                let state = level.clamp(0, i64::from(levels) - 1) as usize;
                let world = world * self.composite_local(e, k);
                let piece_world = props.as_ref().map_or(world, |p| world * piece_local(p));
                let preview = self.fire_look(e, k).map(|(_, stage)| stage);
                let stage = preview.unwrap_or_else(|| u8::from(props.as_ref().map_or(burns, |p| p.burn || burns)));
                pieces.push((piece_world, self.piece_file(piece, level, levels), e, stage));
                let Some(states) = piece_name(piece).and_then(|n| logic.as_ref()?.columns.get(&n).cloned()) else { continue };
                for c in states.get(state).into_iter().flatten() {
                    out.push((piece_world * c.local, c.key.clone(), e));
                }
            }
        }

        (out, pieces)
    }

    /// Per frame: places the bridging columns again when the walls changed.
    pub(crate) fn update_columns(&mut self, scene: &mut RenderScene, layer: LayerId) {
        wce_prof!("tile.update_columns");
        if !std::mem::take(&mut self.columns.dirty) {
            return;
        }

        // Only the buildings that changed are walked again (a change of everything forgot them all: `columns_changed`), and put in the
        // list where they are; one that did not place anything before, or no longer does, has the list gathered again.
        let mut gather = std::mem::replace(&mut self.columns.gather, false);
        for e in std::mem::take(&mut self.columns.changed) {
            let old = self.columns.placed.remove(&e);
            if gather {
                continue;
            }

            let p = self.building_placed(e);
            let h = placed_hash(&p);
            let new = Arc::new((p, h));
            let places = |p: &(BuildingPlaced, u64)| !p.0.0.is_empty() || !p.0.1.is_empty();
            match (old.is_some_and(|o| places(&o)), places(&new)) {
                (false, false) => {}
                (true, true) => match self.columns.list.iter_mut().find(|b| b.0 == e) {
                    Some(b) => b.1 = new.clone(),
                    None => gather = true,
                },
                _ => gather = true,
            }

            self.columns.placed.insert(e, new);
        }

        let buildings = if gather {
            wce_prof!("tile.columns.gather");
            self.placed_columns()
        } else {
            std::mem::take(&mut self.columns.list)
        };
        self.show_columns(scene, layer, &buildings);
        self.columns.list = buildings;
    }

    /// The buildings' columns and pieces with effects as entities: those of the buildings that show something else than they did.
    fn show_columns(&mut self, scene: &mut RenderScene, layer: LayerId, buildings: &[(usize, Arc<(BuildingPlaced, u64)>)]) {
        const PRIME: u64 = 1_099_511_628_211;
        let signature =
            if buildings.is_empty() { 0 } else { buildings.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b.1.1).wrapping_mul(PRIME)) };
        if signature == self.columns.signature && (buildings.is_empty() || !self.columns.by_elem.is_empty()) {
            return;
        }

        self.columns.signature = signature;

        // The joints: columns at one spot (scene units) come from the walls on both sides. Found through a grid of cells of that size,
        // where a column's neighbours are in its cell or the ones around it (each column against every other was quadratic).
        let tol = JOINT_TOLERANCE_M / self.unit() as f32;
        let pos = |w: &Float4x4| Float3::new(w.m[0][3], w.m[1][3], w.m[2][3]);
        let columns = buildings.iter().enumerate().flat_map(|(b, p)| p.1.0.0.iter().map(move |c| (b, c))).collect::<Vec<_>>();
        let shared = {
            wce_prof!("tile.columns.joints");
            let cell = |p: Float3| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64, (p.z / tol).floor() as i64);
            let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
            for (i, (_, c)) in columns.iter().enumerate() {
                grid.entry(cell(pos(&c.0))).or_default().push(i);
            }

            columns
                .iter()
                .enumerate()
                .map(|(i, (_, c))| {
                    let p = pos(&c.0);
                    let (x, y, z) = cell(p);
                    let near = (-1..=1).flat_map(|dx| (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| (x + dx, y + dy, z + dz))));
                    near.filter_map(|k| grid.get(&k)).flatten().any(|&j| {
                        let (_, d) = columns[j];
                        let q = pos(&d.0);
                        j != i && d.2 != c.2 && (p.x - q.x).abs() < tol && (p.y - q.y).abs() < tol && (p.z - q.z).abs() < tol
                    })
                })
                .collect::<Vec<_>>()
        };

        // What each building shows, as a hash: its buildings' (kept with what they place) and which of its columns are shared. A
        // building whose hash did not change keeps its entities: placing them all again restarted every torch and dust of the city
        // on each frame a building moved.
        let mut sigs = vec![0xcbf2_9ce4_8422_2325u64; buildings.len()];
        for (&(b, _), &shared) in columns.iter().zip(&shared) {
            sigs[b] = ((sigs[b] ^ buildings[b].1.1).wrapping_mul(PRIME) ^ u64::from(shared)).wrapping_mul(PRIME);
        }

        for (h, (_, p)) in sigs.iter_mut().zip(buildings) {
            for _ in &p.0.1 {
                *h = (*h ^ p.1 ^ 0x9e37).wrapping_mul(PRIME);
            }
        }

        // Only the buildings whose hash changed: their columns (broken where they are shared) and their pieces with effects.
        let mut gone: Vec<EntityId> = vec![];
        let mut shows: Vec<Option<Shows>> = vec![None; buildings.len()];
        let mut kept = 0;
        for (b, (elem, p)) in buildings.iter().enumerate() {
            if self.columns.by_elem.get(elem).is_some_and(|(sig, _)| *sig == sigs[b]) {
                kept += 1;
                continue;
            }

            gone.extend(self.columns.by_elem.remove(elem).into_iter().flat_map(|(_, ids)| ids));
            shows[b] = Some((sigs[b], vec![], p.0.1.clone()));
        }

        for (i, &(b, (world, key, _))) in columns.iter().enumerate() {
            if let Some(show) = &mut shows[b] {
                show.1.push((*world, key.clone(), i64::from(shared[i])));
            }
        }

        // The buildings that place nothing now.
        if self.columns.by_elem.len() != kept {
            let now = buildings.iter().map(|b| b.0).collect::<HashSet<_>>();
            self.columns.by_elem.retain(|elem, (_, ids)| {
                let stays = now.contains(elem);
                if !stays {
                    gone.append(ids);
                }

                stays
            });
        }

        scene.remove_ids(&gone);
        let unit = self.unit() as f32;
        for (&(elem, _), show) in buildings.iter().zip(shows) {
            let Some((sig, columns, pieces)) = show else { continue };
            let mut ids = vec![];
            let mut effect_pieces = pieces;
            for (world, ..) in &mut effect_pieces {
                *world = self.lifted_with(elem, *world);
            }

            for (world, key, level) in columns {
                let world = self.lifted_with(elem, world);
                let Some(model) = self.column_model(&key) else { continue };
                for (base, levels) in &model.pieces {
                    let file = piece_model(base, level, *levels);
                    let mi = MeshInstance { model: file.clone(), lod: true, p5: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
                    let id = scene.add(layer, world, Payload::MeshInstance(mi), self.source(item_of(elem)));
                    if let Some(en) = scene.find_mut(id) {
                        en.locked = true;
                    }

                    ids.push(id);
                    effect_pieces.push((world, file, elem, 0));
                }
            }

            // The pieces' effects, in their model space; a burning piece's fire over its whole mesh.
            for (world, file, elem, stage) in effect_pieces {
                if let Some(mesh) = (stage > 0).then(|| self.piece_triangles(&file)).flatten() {
                    for effect in super::fire::stage_effects(stage) {
                        let vfx = VfxEmitter { effect: (*effect).to_owned(), scale: 1.0 / unit, mesh: Some(mesh.clone()), started: false };
                        let id = scene.add(layer, world, Payload::VfxEmitter(vfx), self.source(item_of(elem)));
                        if let Some(en) = scene.find_mut(id) {
                            en.locked = true;
                        }

                        ids.push(id);
                    }
                }

                let Some(effects) = self.piece_effects(&file) else { continue };
                for fx in effects.iter().filter(|fx| shown_effect(fx, stage == 1)) {
                    let at = world * translation(Float3::new(fx.position[0], fx.position[1], fx.position[2])) * quat_matrix(fx.rotation);
                    let vfx = VfxEmitter { effect: fx.effect.clone(), scale: fx.scale / unit, mesh: None, started: false };
                    let id = scene.add(layer, at, Payload::VfxEmitter(vfx), self.source(item_of(elem)));
                    if let Some(en) = scene.find_mut(id) {
                        en.locked = true;
                    }

                    ids.push(id);
                }
            }

            self.columns.by_elem.insert(elem, (sig, ids));
        }

        // No touch: the removals are logged and the entities added are new to the scene's followers; a touch made the renderer build its
        // draws and every overlay again on each frame a building moved.
    }

    /// The elements were renumbered: what is kept by element follows; the entities of a removed building are gone already.
    pub(crate) fn columns_shifted(&mut self, map: &super::shift::ElementMap) {
        map.keys(&mut self.columns.by_elem);
        map.keys(&mut self.columns.placed);
        map.set(&mut self.columns.changed);
        for placed in self.columns.placed.values_mut() {
            if placed.0.0.iter().any(|c| map.map(c.2) != Some(c.2)) || placed.0.1.iter().any(|p| map.map(p.2) != Some(p.2)) {
                let ((mut columns, mut pieces), h) = (**placed).clone();
                for c in &mut columns {
                    c.2 = map.map(c.2).unwrap_or(c.2);
                }

                for p in &mut pieces {
                    p.2 = map.map(p.2).unwrap_or(p.2);
                }

                *placed = Arc::new(((columns, pieces), h));
            }
        }

        self.columns.dirty = true;
        self.columns.gather = true;
    }

    /// Forgets what was read of the buildings whose files changed.
    pub(crate) fn forget_columns(&mut self, changed: &dyn Fn(&str) -> bool) {
        self.columns.logic.retain(|k, _| !changed(k));
        self.columns.relevant.retain(|k, _| !changed(k));

        // By file: few, and quickly read again.
        self.columns.models.clear();
        self.columns.metas.clear();
    }

    /// Forgets the columns (the scene they were in is gone).
    pub(crate) fn reset_columns(&mut self) {
        self.columns.by_elem.clear();
        self.columns.signature = 0;
        self.columns.dirty = true;
        self.columns.gather = true;
        self.columns.placed.clear();
        self.columns.changed.clear();
        self.columns.list.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{destruct_name, emitter_effect, piece_name};

    #[test]
    fn piece_names() {
        assert_eq!(
            piece_name("rigidmodels/buildings/roman_fort_straight/roman_fort_straight_piece01_destruct01.rigid_model_v2").as_deref(),
            Some("piece01")
        );
        assert_eq!(piece_name("a/b/x_piece12_destruct03_0.rigid_model_v2").as_deref(), Some("piece12"));
    }

    #[test]
    fn destruct_names() {
        assert_eq!(destruct_name("a/b/x_piece12_destruct03_0.rigid_model_v2").as_deref(), Some("piece12_destruct03"));
        assert_eq!(destruct_name("a/b/x_piece01_destruct01.rigid_model_v2").as_deref(), Some("piece01_destruct01"));
        assert_eq!(destruct_name("a/b/x_piece01"), None);
    }

    #[test]
    fn emitter_keys() {
        assert_eq!(emitter_effect("piece01_destruct01_emitter_action_vfx_torch_fire_small_01"), Some("action_vfx_torch_fire_small"));
        assert_eq!(emitter_effect("piece01_destruct01_emitter"), None);
    }
}
