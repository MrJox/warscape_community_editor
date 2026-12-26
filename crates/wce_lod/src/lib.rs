//! Makes the lower levels of detail (LODs) of rigid models (`rigid_model_v2`), for the Unit and Tile tools' LODs window.
//!
//! [`levels`] says what a model has, [`generate`] makes the LODs asked for, each from LOD 0, and leaves the others as they are. A LOD goes
//! down to its share of LOD 0's triangles ([`Kind::shares`]) and gets more when its outline changed, holes opened or its look went
//! wrong past the limits of [`Silhouette`]. The method and its measurements: docs/plans/lod_generation.md.

mod geom;
mod inner;
mod kind;
mod pictures;
mod simplify;
#[cfg(test)]
mod tests;
mod view;

use std::collections::HashMap;

use rpfm_lib::files::rigidmodel::materials::MaterialType;
use rpfm_lib::files::rigidmodel::{Lod, RigidModel};
use rpfm_lib::files::{Encodeable, EncodeableExtraData};

use geom::{Mesh, drawn, join, moves};
pub use kind::Kind;
use simplify::{Far, Simplifier};
pub use view::Difference;
use view::Reference;

/// Up to which distance the game's models show LOD 0, 1, 2, ... (nearly all of them).
pub const DISTANCES: [f32; 5] = [100.0, 200.0, 400.0, 500.0, 1000.0];

/// A model with fewer triangles gains nothing from LODs.
pub const SMALL: usize = 48;

/// A LOD keeps at least this many triangles.
const LEAST: usize = 12;

/// The most triangles the limits may add: this many times the target.
const CEILING: f32 = 3.0;
const STEP: f32 = 1.25;

/// But this many a building's or a prop's LOD may always have: fewer save nothing.
const FREE: f32 = 400.0;

/// The first LOD far enough for the small pictures [`Far`] goes by, and that of what moves: from more sides, it takes longer.
const FAR: usize = 2;
const FAR_MOVING: usize = 3;

/// A LOD made by its pictures starts from this many times its triangles.
const START: usize = 2;
const START_LEAST: usize = 400;

/// Without its inner faces a model whose kind has no [`Kind::inner_limits`] may differ by this much, seen from anywhere (%).
const SEALED: f32 = 0.5;

/// How much a LOD's look may differ from LOD 0's before it gets more triangles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Silhouette {
    Strict,
    #[default]
    Normal,
    Off,
}

impl Silhouette {
    /// The largest outline change, and as many holes, at a LOD (%).
    pub fn limit(self, level: usize) -> f32 {
        let normal = [0.0, 2.0, 4.0, 8.0, 12.0][level.min(4)];
        match self {
            Silhouette::Strict => normal * 0.5,
            Silhouette::Normal => normal,
            Silhouette::Off => f32::MAX,
        }
    }

    /// How wrong a LOD made by its pictures may look (%): of what stands still.
    fn look_limit(self, level: usize) -> f32 {
        let normal = [0.0, 0.5, 1.0, 2.0, 3.0][level.min(4)];
        match self {
            Silhouette::Strict => normal * 0.5,
            Silhouette::Normal => normal,
            Silhouette::Off => f32::MAX,
        }
    }
}

/// Which faces that only show from odd sides go in the far LODs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InnerFaces {
    Keep,

    /// Linings and insides, as the game's own LODs mostly do.
    #[default]
    Linings,

    /// Also the flat ends that close an opening upwards or downwards (a trouser waist): the game's LODs drop about a third of them.
    LiningsAndCaps,
}

/// What to do with a mesh (a block of LOD 0) in the LODs made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshRule {
    #[default]
    Simplify,

    /// As in LOD 0.
    Keep,

    /// Gone from this LOD on.
    DropFrom(usize),
}

/// A LOD to make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// 1 and up.
    pub level: usize,

    /// Of LOD 0's triangles.
    pub share: f32,

    /// Up to which distance it is shown (metres).
    pub distance: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub kind: Kind,
    pub silhouette: Silhouette,

    pub inner_faces: InnerFaces,

    /// The first LOD whose inner faces go; 0: the kind's own ([`Kind::inner_faces_from`]).
    pub inner_faces_from: usize,

    /// Per mesh of LOD 0 (missing ones: simplified).
    pub meshes: Vec<MeshRule>,
}

impl Settings {
    fn drops_inner_faces(&self, level: usize) -> bool {
        let from = if self.inner_faces_from == 0 { self.kind.inner_faces_from() } else { self.inner_faces_from };
        self.inner_faces != InnerFaces::Keep && level >= from
    }

    /// Whether a LOD may be made by what it looks like from its distance ([`Far`]), without what doesn't show. `moves`: it is seen from all
    /// sides ([`Kind::stands_still`] says no), or has bones.
    fn by_pictures(&self, level: usize, moves: bool) -> bool {
        level >= if moves { FAR_MOVING } else { FAR } && self.kind.by_pictures() && self.drops_inner_faces(level)
    }
}

/// A LOD a model has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub triangles: usize,
    pub distance: f32,

    /// No fewer triangles than the LOD before: a copy in all but name.
    pub copy: bool,
}

/// How a made LOD came out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Made {
    pub level: usize,
    pub target: usize,
    pub triangles: usize,
    pub difference: Difference,

    /// How wrong it looks from its distance, its shading and texture included (% of what is seen); 0 where that wasn't looked at.
    pub look: f32,

    /// The outline, the holes and the look are within the limits.
    pub within: bool,
}

/// A model's file.
pub fn encode(m: &RigidModel) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(vec![]);
    m.clone().encode(&mut out, &Some(EncodeableExtraData::default())).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// The LODs of a model.
pub fn levels(m: &RigidModel) -> Vec<Level> {
    let count = |l: &Lod| l.mesh_blocks().iter().filter(|b| drawn(b)).map(|b| b.mesh().indices().len() / 3).sum::<usize>();
    let mut out: Vec<Level> = vec![];
    for l in m.lods() {
        let triangles = count(l);
        let copy = out.last().is_some_and(|p| triangles as f32 >= p.triangles as f32 * 0.98);
        out.push(Level { triangles, distance: *l.visibility_distance(), copy });
    }

    out
}

/// The meshes of LOD 0: name and triangles, by block; none for the blocks that are only copied.
pub fn meshes(m: &RigidModel) -> Vec<Option<(String, usize)>> {
    let blocks = m.lods().first().map(|l| l.mesh_blocks().as_slice()).unwrap_or_default();
    blocks.iter().map(|b| drawn(b).then(|| (b.mesh().name().clone(), b.mesh().indices().len() / 3))).collect()
}

/// Why LODs can't be made for a model; none: they can.
pub fn refusal(m: &RigidModel) -> Option<String> {
    if !wce_formats::rigid_model::drawn_version(*m.version()) {
        return Some(format!("version {} models aren't supported", m.version()));
    }

    let Some(lod0) = m.lods().first() else { return Some("the model is empty".to_owned()) };
    for b in lod0.mesh_blocks() {
        let t = *b.mesh().material_type();
        let name = format!("{t:?}");

        // None of the game's cloth and rope models has LODs either: their simulation tables name vertices and meshes by number.
        if name.contains("Cloth") || name.contains("Rope") {
            return Some("models with simulated cloth or ropes keep their full detail, as the game's own do".to_owned());
        }

        if name.contains("Tree") || matches!(t, MaterialType::Grass | MaterialType::CampaignVegetation) {
            return Some("trees and plants aren't supported yet".to_owned());
        }
    }

    (!lod0.mesh_blocks().iter().any(drawn)).then(|| "the model has no drawn mesh".to_owned())
}

/// Makes the LODs asked for, from LOD 0. LOD 0 and the LODs not asked for stay as they are, but for LOD 0's distance when it would hide the
/// new ones.
pub fn generate(m: &RigidModel, requests: &[Request], settings: &Settings) -> Result<(RigidModel, Vec<Made>), String> {
    if let Some(why) = refusal(m) {
        return Err(why);
    }

    let mut requests = requests.to_vec();
    requests.sort_by_key(|r| r.level);
    requests.dedup_by_key(|r| r.level);
    let have = levels(m);
    for level in 1..=requests.last().map_or(0, |r| r.level) {
        if level >= have.len() && !requests.iter().any(|r| r.level == level) {
            return Err(format!("LOD {level} is missing: it has to be made too"));
        }
    }

    if requests.first().is_some_and(|r| r.level == 0) {
        return Err("LOD 0 is the model itself".to_owned());
    }

    let lod0 = &m.lods()[0];
    let rule = |block: u32| settings.meshes.get(block as usize).copied().unwrap_or_default();
    let full = join(lod0);
    if full.t.is_empty() {
        return Err("the model has no triangles".to_owned());
    }

    let moves = moves(lod0) || !settings.kind.stands_still();
    let mut chosen: HashMap<usize, (Mesh, Made)> = HashMap::new();
    for group in groups(&requests, settings, moves) {
        // What these LODs are made from and measured against: LOD 0 without the meshes and the inner faces that go.
        let first = group[0].level;
        let mut base = full.clone();
        base.t.retain(|t| !matches!(rule(full.v[t[0] as usize].block), MeshRule::DropFrom(from) if first >= from));
        let poses = settings.by_pictures(first, moves).then(|| pictures::poses(&base, moves)).flatten();
        let by_pictures = poses.is_some();
        if settings.drops_inner_faces(first) && (!by_pictures || settings.inner_faces == InnerFaces::LiningsAndCaps) {
            base = without_inner_faces(base, settings.kind, settings.inner_faces == InnerFaces::LiningsAndCaps);
        }

        let kept: Vec<[u32; 3]> = base.t.iter().copied().filter(|t| rule(base.v[t[0] as usize].block) == MeshRule::Keep).collect();
        let reference = Reference::new(&base);
        let compare = |m: &Mesh| if by_pictures && !moves { reference.compare_from_above(m) } else { reference.compare(m) };
        let mut moving = base.clone();
        moving.t.retain(|t| rule(base.v[t[0] as usize].block) != MeshRule::Keep);

        // Every count that may be tried, in one way down.
        let mut tries: Vec<(usize, usize)> = vec![];
        for r in &group {
            let target = target(r, &full);
            let most = (target as f32 * CEILING).max(if by_pictures && settings.kind.stands() { FREE } else { 0.0 });
            let mut n = target as f32;
            loop {
                tries.push(((n as usize).min(base.t.len()), r.level));
                if n >= most || n as usize >= base.t.len() || settings.silhouette == Silhouette::Off {
                    break;
                }

                n = (n * STEP + 2.0).min(most);
            }
        }

        tries.sort_unstable_by(|a, b| b.cmp(a));
        let with_kept = |mut t: Vec<[u32; 3]>| {
            t.extend_from_slice(&kept);
            Mesh { v: base.v.clone(), t }
        };
        let mut simplifier = Simplifier::new(&moving, &reference);
        let mut made: Vec<(usize, Mesh, f32)> = vec![];
        if let Some(poses) = poses {
            // At the target the plain way down may do better, where little has to go.
            let mut plain = simplifier.clone();
            let most = tries.first().map_or(0, |t| t.0.saturating_sub(kept.len()));
            simplifier.run((most * START).max(START_LEAST));
            let mut far = Far::new(simplifier, &base, &kept, &poses);
            for (i, &(n, level)) in tries.iter().enumerate() {
                far.run(n.saturating_sub(kept.len()));
                let mut mesh = with_kept(far.triangles());
                let mut look = 100.0 * far.wrong() as f32;
                if tries[i + 1..].iter().all(|t| t.1 != level) {
                    plain.run(n.saturating_sub(kept.len()));
                    let other = with_kept(plain.triangles());
                    let others = 100.0 * far.judge(&other) as f32;
                    let worse = |m: &Mesh, look: f32| {
                        let d = compare(m);
                        d.outline + d.holes + look
                    };
                    if worse(&other, others) < worse(&mesh, look) {
                        (mesh, look) = (other, others);
                    }
                }

                made.push((level, mesh, look));
            }
        } else {
            for (n, level) in tries {
                simplifier.run(n.saturating_sub(kept.len()));
                made.push((level, with_kept(simplifier.triangles()), 0.0));
            }
        }

        for r in &group {
            let limit = settings.silhouette.limit(r.level);

            // Never more triangles than the LOD before has.
            let finer =
                chosen.get(&(r.level - 1)).map_or_else(|| have.get(r.level - 1).map_or(usize::MAX, |l| l.triangles), |c| c.1.triangles);
            for (i, (_, mesh, look)) in made.iter().rev().filter(|x| x.0 == r.level).enumerate() {
                if i > 0 && mesh.t.len() > finer {
                    break;
                }

                let difference = compare(mesh);
                let within =
                    difference.outline <= limit && difference.holes <= limit && (moves || *look <= settings.silhouette.look_limit(r.level));
                let m = Made { level: r.level, target: target(r, &full), triangles: mesh.t.len(), difference, look: *look, within };
                chosen.insert(r.level, (mesh.clone(), m));
                if within {
                    break;
                }
            }
        }
    }

    let mut out = m.clone();
    let mut report = vec![];
    for r in &requests {
        let Some((mesh, made)) = chosen.remove(&r.level) else { continue };
        let lod = rebuild(lod0, &mesh, r.distance);
        match out.lods_mut().get_mut(r.level) {
            Some(l) => *l = lod,
            None => out.lods_mut().push(lod),
        }

        report.push(made);
    }

    // A single LOD's distance is often a placeholder.
    let next = out.lods().get(1).map(|l| *l.visibility_distance());
    if let Some(next) = next.filter(|n| *out.lods()[0].visibility_distance() <= 0.0 || out.lods()[0].visibility_distance() >= n) {
        out.lods_mut()[0].set_visibility_distance(DISTANCES[0].min(next * 0.5));
    }

    Ok((out, report))
}

/// A cap: a patch that faces up or down at least this much, and is not wholly in the open (a sole, a pauldron's top).
const CAP_LEVEL: f32 = 0.6;
const CAP_OPEN: f32 = 0.9;

/// The mesh without its inner faces; fewer of them, or none, go when a side would be seen to miss something.
fn without_inner_faces(m: Mesh, kind: Kind, caps: bool) -> Mesh {
    let (mut patches, whole) = (inner::patches(&m), Reference::new(&m));
    if caps {
        for p in patches.iter_mut().filter(|p| p.level > CAP_LEVEL && p.open < CAP_OPEN) {
            p.open = 0.0;
        }
    }

    let mut cutoff = kind.inner_cutoff();
    while cutoff > 0.01 {
        let mut kept = patches.iter().map(|p| p.open >= cutoff);
        let mut outer = m.clone();
        outer.t.retain(|_| kept.next().unwrap_or(true));
        if outer.t.len() == m.t.len() {
            break;
        }

        let (d, (outline, holes)) = match kind.inner_limits() {
            Some(limits) => (whole.compare_from_sides(&outer), limits),
            None => (whole.compare(&outer), (SEALED, SEALED)),
        };
        if !outer.t.is_empty() && d.outline <= outline && d.holes <= holes {
            return outer;
        }

        cutoff = if cutoff > 0.1 { cutoff - 0.1 } else { cutoff * 0.5 };
    }

    m
}

fn target(r: &Request, full: &Mesh) -> usize {
    ((full.t.len() as f32 * r.share).round() as usize).clamp(LEAST.min(full.t.len()), full.t.len())
}

/// The LODs made from the same faces of LOD 0, together.
fn groups(requests: &[Request], settings: &Settings, moves: bool) -> Vec<Vec<Request>> {
    let state = |r: &Request| {
        let dropped = settings.meshes.iter().filter(|m| matches!(m, MeshRule::DropFrom(from) if r.level >= *from)).count();
        (settings.drops_inner_faces(r.level), settings.by_pictures(r.level, moves), dropped)
    };
    requests.chunk_by(|a, b| state(a) == state(b)).map(<[Request]>::to_vec).collect()
}

/// A LOD of LOD 0's blocks with the mesh's triangles: materials and names as they are, the vertices left untouched.
fn rebuild(lod0: &Lod, m: &Mesh, distance: f32) -> Lod {
    let mut of_block: Vec<Vec<u32>> = vec![vec![]; lod0.mesh_blocks().len()];
    for t in &m.t {
        let block = m.v[t[0] as usize].block as usize;
        of_block[block].extend(t.map(|i| m.v[i as usize].src));
    }

    let mut out = lod0.clone();
    out.set_visibility_distance(distance);
    let mut blocks = vec![];
    for (mut b, corners) in std::mem::take(out.mesh_blocks_mut()).into_iter().zip(of_block) {
        if !drawn(&b) {
            blocks.push(b);
            continue;
        }

        if corners.is_empty() {
            continue;
        }

        let (mut new, mut vertices) = (HashMap::new(), vec![]);
        let indices = corners
            .into_iter()
            .map(|src| {
                *new.entry(src).or_insert_with(|| {
                    vertices.push(b.mesh().vertices()[src as usize].clone());
                    vertices.len() as u16 - 1
                })
            })
            .collect();
        b.mesh_mut().set_vertices(vertices);
        b.mesh_mut().set_indices(indices);
        blocks.push(b);
    }

    out.set_mesh_blocks(blocks);
    out
}

/// The LODs worth making by default for a model of this kind: those it lacks and those that only copy the one before.
pub fn wanted(m: &RigidModel, kind: Kind) -> Vec<bool> {
    let have = levels(m);
    let small = have.first().is_none_or(|l| l.triangles < SMALL);
    let count = have.len().max(kind.shares().len() + 1);
    (0..count).map(|i| i > 0 && !small && have.get(i).is_none_or(|l| l.copy)).collect()
}

/// The usual request for a LOD of a model of this kind: the kind's share (times `detail`) and the distance the model has, or the usual one.
pub fn request(m: &RigidModel, kind: Kind, level: usize, detail: f32) -> Request {
    let shares = kind.shares();
    let share = shares.get(level.max(1) - 1).copied().unwrap_or_else(|| shares[shares.len() - 1] * 0.5);
    let distance = m.lods().get(level).map(|l| *l.visibility_distance()).filter(|d| *d > 0.0);
    let usual = DISTANCES.get(level).copied().unwrap_or(1000.0);
    Request { level, share: (share * detail).clamp(0.005, 1.0), distance: distance.unwrap_or(usual) }
}
