//! What changed since the tile was last saved (`wce_tile::changes`; docs/editor.md, "Changes since saved"): the scene's elements added,
//! removed, moved or with other values, and the regions of the height, blend and ground type maps that differ, listed in the Tile panel,
//! marked in the viewport and each put back as it was saved (one undo entry each).
//!
//! What is compared against is the tile as saved: its scene as last saved (kept at each save; before the first, the scene as it was
//! read when the tile opened, its prefab references filled: `TedScene::origin_shared`) and its maps on disk, compared on a thread of
//! its own while the list is open, once the tile has been still for a moment after an edit. Nothing is compared while the document has
//! no changes.

use std::path::PathBuf;
use std::sync::Arc;

use wce_editor_core::command::History;
use wce_editor_core::document::Document;
use wce_formats::xml_doc::XmlDoc;
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::{EntityId, Overlay, Payload, RenderScene, overlay_colour};
use wce_tile::blend_field::BlendField;
use wce_tile::changes::{AttrChange, Kind, MapRegion, diff, map_diff, region_pixels};
use wce_tile::ground_type_field::GroundTypeField;
use wce_tile::height_field::HeightField;
use wce_tile::project_files::{PREFAB_ATTR, TED_FILE, WCE_FILE};
use wce_tile::ted_scene::TedScene;
use wce_tile::variations::VALUES;
use wce_tile::world_transform::world_transform;

use super::commands::{BlendFillCommand, GroundFillCommand, HeightFillCommand};
use super::{Follow, Job, JobPoll, Placement, TERRAIN, Tile, TileDocument};

/// How long the tile must stay as it is after an edit before it is compared again.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// A changed element of the scene, as the list shows it and reverting needs it.
#[derive(Clone, Debug)]
pub struct ChangeItem {
    pub kind: Kind,
    pub type_: String,
    pub name: String,

    /// Its layer path (of the saved copy for a removed one).
    pub layer: String,
    pub attrs: Vec<AttrChange>,
    pub contents: bool,

    /// Outside the scene graph (the vegetation's and grass's settings, the camera): only its values go back.
    pub settings: bool,

    /// Only its heights changed (`wce_tile::changes::Change::heights_only`): it followed the ground.
    pub heights_only: bool,

    /// Its values per variation differ.
    pub variations: bool,

    /// A prefab reference.
    pub prefab: bool,

    /// How many elements it is (a removed or added layer or group: it and the elements it holds, all the way down).
    pub count: usize,

    /// Moved into an added group or out of a removed one: that group's item (an index of the list).
    pub inside: Option<usize>,

    /// Where it is in the document now (the child numbers from the root, `children` elements included), where it goes back to and in
    /// front of what there (none: at the end).
    path: Option<Vec<u32>>,
    parent_path: Option<Vec<u32>>,
    before_path: Option<Vec<u32>>,

    /// Its block as saved (a removed, moved or changed element's, its values per variation with it), lines at column 0.
    old_text: Option<Arc<Vec<u8>>>,

    /// Where it is (metres, x z) and where it was (a moved or removed one's saved place).
    pub at: Option<[f32; 2]>,
    pub was: Option<[f32; 2]>,
}

impl ChangeItem {
    /// Whether the container it goes back to is in the scene (not so for one moved out of a group removed since).
    #[must_use]
    pub fn parent_known(&self) -> bool {
        self.parent_path.is_some()
    }
}

/// Which of the ground's maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MapKind {
    Height,
    Blend,
    Ground,
}

impl MapKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Height => "heights",
            Self::Blend => "ground textures (blend map)",
            Self::Ground => "ground types",
        }
    }
}

/// A region of a map that differs from the saved one: its blocks, and where it is (metres: x0, z0, x1, z1).
#[derive(Clone, Debug)]
pub struct GroundChange {
    pub map: MapKind,
    pub region: MapRegion,
    pub rect_m: [f32; 4],

    /// The biggest change of a height in it (metres), of the others the share of its pixels that differ.
    pub amount: f32,
}

/// The saved maps, kept while they differ: what reverting a region puts back.
#[derive(Default)]
struct SavedMaps {
    height: Option<Vec<f64>>,
    blend: Option<BlendField>,
    ground: Option<GroundTypeField>,
}

/// What the tile changed since it was saved.
pub struct ChangesReport {
    /// The history's version it was made at: it stands for the tile while that is the history's.
    pub version: u64,
    pub items: Vec<ChangeItem>,
    pub ground: Vec<GroundChange>,

    /// The file compared against, and what was not compared (and why).
    pub saved: PathBuf,
    pub notes: Vec<String>,
    pub seconds: f64,
    maps: SavedMaps,
}

impl ChangesReport {
    /// The elements' changes of each kind: added, removed, changed, moved, reordered.
    #[must_use]
    pub fn counts(&self) -> [usize; 5] {
        let n = |k: Kind| self.items.iter().filter(|i| i.kind == k).count();
        [n(Kind::Added), n(Kind::Removed), n(Kind::Changed), n(Kind::Moved), n(Kind::Reordered)]
    }
}

/// What the Tile panel shows of the changes now.
pub enum ChangesView {
    /// No changes (the document is as saved).
    None,

    /// Being compared (`Some`: the last list, from before the latest edits).
    Working(Option<Arc<ChangesReport>>),
    Ready(Arc<ChangesReport>),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct ChangesState {
    job: Option<Job<Result<ChangesReport, String>>>,

    /// The scene's text as last saved (`None` before the first save: the scene as read).
    pub(crate) saved_text: Option<Arc<Vec<u8>>>,

    /// The range the folder's height map is stored with (`None`: the heights' own; a Save as elsewhere may give them another).
    pub(crate) saved_height_range: Option<(f64, f64)>,

    /// A stage's maps as it last saved them (a stage writes something else, never its own files): compared against instead of the files.
    pub(crate) stage_maps: Option<Arc<StageMaps>>,
    job_version: u64,
    report: Option<Arc<ChangesReport>>,
    error: Option<(u64, String)>,
    pending: Option<(u64, std::time::Instant)>,

    /// The list is open: compared and marked in the viewport.
    pub(crate) wanted: bool,

    /// The item (`Some(k)`, the list's) or ground region (`Some(items + k)`) picked in the list: marked bigger.
    pub(crate) picked: Option<usize>,
    entity: EntityId,
    drawn: Option<(usize, Option<usize>)>,
}

/// A stage's maps as it last saved them: the heights (metres, row by row), the blend and the ground types.
#[derive(Default)]
pub(crate) struct StageMaps {
    pub(crate) height: Option<Vec<f64>>,
    pub(crate) blend: Option<BlendField>,
    pub(crate) ground: Option<GroundTypeField>,
}

/// What the job reads and compares.
struct Inputs {
    version: u64,
    saved: PathBuf,
    dir: PathBuf,
    stage: Option<Arc<StageMaps>>,
    baseline: Arc<Vec<u8>>,
    text: Vec<u8>,
    unit: f64,
    height: Option<HeightNow>,
    blend: Option<(Vec<u16>, u32, u32, [f64; 4])>,
    ground: Option<(Vec<u8>, u32, u32, [f64; 4])>,
    notes: Vec<String>,
}

/// The heights now (scene units), the range the saved map is stored with (its numbers are read with it) and how a pixel is placed
/// (metres: x = px * sx + ox, z = pz * sz + oz).
struct HeightNow {
    v: Vec<f64>,
    w: u32,
    h: u32,
    min: f64,
    scale: f64,
    place: [f64; 4],
}

/// The elements below an element, all the way down (their values per variation aside).
fn held(sc: &TedScene, e: usize) -> usize {
    let els = sc.doc().elements();
    sc.children(e).into_iter().filter(|&c| els[c].name != VALUES).map(|c| 1 + held(sc, c)).sum()
}

/// An element's child numbers from the root (`children` elements included).
fn path_of(doc: &XmlDoc, mut e: usize) -> Vec<u32> {
    let els = doc.elements();
    let mut out = vec![];
    while let Some(p) = els[e].parent {
        out.push(els[p].children.iter().position(|&c| c == e).unwrap_or(0) as u32);
        e = p;
    }

    out.reverse();
    out
}

/// The element at a path ([`path_of`]).
fn element_at(doc: &XmlDoc, path: &[u32]) -> Option<usize> {
    let mut e = *doc.roots().first()?;
    for &k in path {
        e = *doc.elements()[e].children.get(k as usize)?;
    }

    Some(e)
}

/// A map's place: x = px * sx + ox (metres), of a map `w` x `h` over the bordered tile.
fn place(t: &Tile, w: u32, h: u32) -> [f64; 4] {
    let p = &t.project;
    let (b, ex, ez) = (p.border_m(), p.extent_x(), p.extent_z());
    [(ex + 2.0 * b) / f64::from(w), (ez + 2.0 * b) / f64::from(h), -b, -b]
}

fn rect_m(r: &MapRegion, at: [f64; 4]) -> [f32; 4] {
    let (x0, y0, x1, y1) = r.rect;
    [
        (f64::from(x0) * at[0] + at[2]) as f32,
        (f64::from(y0) * at[1] + at[3]) as f32,
        (f64::from(x1) * at[0] + at[2]) as f32,
        (f64::from(y1) * at[1] + at[3]) as f32,
    ]
}

fn work(i: Inputs) -> Result<ChangesReport, String> {
    let started = std::time::Instant::now();
    let Inputs { version, saved, dir, stage, baseline, text, unit, height, blend, ground: ground_now, mut notes } = i;
    let (saved_scene, now_scene) = rayon::join(|| TedScene::parse(baseline.to_vec()), move || TedScene::parse(text));
    let (old, new) = (saved_scene?, now_scene?);
    let changes = diff(&old, &new);
    let metres = |sc: &TedScene, e: usize| {
        let p = world_transform(sc, e).position;
        [(p.x / unit) as f32, (p.z / unit) as f32]
    };
    let placed = |sc: &TedScene, e: usize| sc.doc().get(e, "position").is_some().then(|| metres(sc, e));
    let items = changes
        .iter()
        .map(|c| {
            let (sc, e) = match (c.new, c.old) {
                (Some(n), _) => (&new, n),
                (None, Some(o)) => (&old, o),
                (None, None) => unreachable!("a change is of an element"),
            };
            let prefab = sc.doc().get(e, PREFAB_ATTR).is_some();
            let count = if matches!(c.kind, Kind::Added | Kind::Removed) { 1 + held(sc, e) } else { 1 };
            ChangeItem {
                kind: c.kind,
                type_: sc.type_of(e).to_owned(),
                name: sc.name(e),
                layer: sc.layer_path(e),
                attrs: c.attrs.clone(),
                contents: c.contents,
                settings: c.settings,
                heights_only: c.heights_only,
                variations: c.variations,
                prefab,
                count,
                inside: c.inside,
                path: c.new.map(|n| path_of(new.doc(), n)),
                parent_path: c.old_parent.map(|p| path_of(new.doc(), p)),
                before_path: c.old_before.map(|p| path_of(new.doc(), p)),
                old_text: c.old.filter(|_| !c.settings && c.kind != Kind::Reordered).map(|o| Arc::new(old.block_text(o))),
                at: c.new.and_then(|n| placed(&new, n)),
                was: c.old.filter(|_| matches!(c.kind, Kind::Removed | Kind::Moved)).and_then(|o| placed(&old, o)),
            }
        })
        .collect::<Vec<_>>();

    // The maps.
    let mut ground = vec![];
    let mut maps = SavedMaps::default();
    if let Some(hn) = height {
        let path = dir.join("height_map_0.png");
        let read = match stage.as_ref().and_then(|s| s.height.clone()) {
            Some(sv) => Ok(Some(sv).filter(|sv| sv.len() == (hn.w * hn.h) as usize)),
            None => std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| wce_formats::png_file::PngFile::parse(&b).map_err(|e| e.to_string()))
                .and_then(|png| HeightField::from_png(&png, hn.min, hn.scale))
                .map(|saved| {
                    ((saved.width(), saved.height()) == (hn.w, hn.h)).then(|| {
                        (0..hn.h).flat_map(|y| (0..hn.w).map(move |x| (x, y))).map(|(x, y)| saved.metres(x, y)).collect::<Vec<f64>>()
                    })
                }),
        };
        match read {
            Ok(saved) => {
                if let Some(sv) = saved {
                    // Within a step and a half of the map's 16 bits: what a save and a read again change.
                    let tol = hn.scale / 65535.0 * 1.5 + 1e-6;
                    let regions = map_diff(hn.w, hn.h, &|k| (sv[k] - hn.v[k]).abs() > tol);
                    for r in regions {
                        let amount = region_pixels(&r, hn.w, hn.h)
                            .map(|(x, y)| (sv[(y * hn.w + x) as usize] - hn.v[(y * hn.w + x) as usize]).abs())
                            .fold(0.0, f64::max);
                        ground.push(GroundChange {
                            map: MapKind::Height,
                            rect_m: rect_m(&r, hn.place),
                            region: r,
                            amount: (amount / unit) as f32,
                        });
                    }

                    if ground.iter().any(|g| g.map == MapKind::Height) {
                        maps.height = Some(sv);
                    }
                } else {
                    notes.push("the heights: the saved map is of another size".to_owned());
                }
            }

            Err(e) => notes.push(format!("the heights: {}: {e}", path.display())),
        }
    }

    if let Some((now, w, h, at)) = blend {
        let path = dir.join("blend_map.tif");
        match stage.as_ref().and_then(|s| s.blend.clone()).map_or_else(|| BlendField::read(&path), Ok) {
            Ok(saved) if (saved.width(), saved.height()) == (w, h) => {
                let sw = saved.weights();
                let regions = map_diff(w, h, &|k| sw[k * 16..k * 16 + 16] != now[k * 16..k * 16 + 16]);
                let any = !regions.is_empty();
                for r in regions {
                    let amount = r.pixels as f32 / (r.blocks.len() as f32 * (wce_tile::changes::BLOCK * wce_tile::changes::BLOCK) as f32);
                    ground.push(GroundChange { map: MapKind::Blend, rect_m: rect_m(&r, at), region: r, amount });
                }

                if any {
                    maps.blend = Some(saved);
                }
            }

            Ok(_) => notes.push("the ground textures: the saved blend map is of another size".to_owned()),
            Err(e) => notes.push(format!("the ground textures: {e}")),
        }
    }

    if let Some((now, w, h, at)) = ground_now {
        let from_file = || {
            std::fs::read_dir(&dir)
                .ok()
                .and_then(|r| {
                    r.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("ground_type_map.png")))
                })
                .ok_or_else(|| "no ground_type_map.png saved".to_owned())
                .and_then(|p| GroundTypeField::read(&p))
        };
        match stage.as_ref().and_then(|s| s.ground.clone()).map_or_else(from_file, Ok) {
            Ok(saved) if (saved.width(), saved.height()) == (w, h) => {
                let sv = saved.rgba();
                let regions = map_diff(w, h, &|k| sv[k * 4..k * 4 + 3] != now[k * 4..k * 4 + 3]);
                let any = !regions.is_empty();
                for r in regions {
                    let amount = r.pixels as f32 / (r.blocks.len() as f32 * (wce_tile::changes::BLOCK * wce_tile::changes::BLOCK) as f32);
                    ground.push(GroundChange { map: MapKind::Ground, rect_m: rect_m(&r, at), region: r, amount });
                }

                if any {
                    maps.ground = Some(saved);
                }
            }

            Ok(_) => notes.push("the ground types: the saved map is of another size".to_owned()),
            Err(e) => notes.push(format!("the ground types: {e}")),
        }
    }

    Ok(ChangesReport { version, items, ground, saved, notes, seconds: started.elapsed().as_secs_f64(), maps })
}

/// A kind's colour in the viewport and the list.
#[must_use]
pub fn kind_colour(k: Kind) -> [f32; 3] {
    match k {
        Kind::Added => [0.3, 0.9, 0.35],
        Kind::Removed => [0.95, 0.25, 0.2],
        Kind::Changed => [1.0, 0.75, 0.2],
        Kind::Moved => [0.35, 0.65, 1.0],
        Kind::Reordered => [0.3, 0.85, 0.85],
    }
}

/// The ground regions' colour.
pub const GROUND_COLOUR: [f32; 3] = [0.85, 0.45, 1.0];

impl TileDocument {
    /// Per frame: the changes compared again when wanted (the list is open) and the tile changed, and their marks in the viewport.
    pub fn update_changes(&mut self, scene: &mut RenderScene) {
        let version = self.history.version();
        let modified = Document::modified(self);
        self.tile_mut().history_version = version;
        self.finish_changes_job();
        let t = self.tile_mut();
        if !t.saved_diff.wanted || !modified {
            t.show_changes(scene, None);
            return;
        }

        let report = t.saved_diff.report.clone();
        t.show_changes(scene, report.as_deref());
        let have = report.as_ref().is_some_and(|r| r.version == version)
            || t.saved_diff.error.as_ref().is_some_and(|(v, _)| *v == version)
            || (t.saved_diff.job.is_some() && t.saved_diff.job_version == version);
        if have || t.saved_diff.job.is_some() || t.stroke_open || t.drag_open {
            return;
        }

        // Once the tile has been still for a moment (the first time at once).
        let now = std::time::Instant::now();
        if report.is_some() {
            match t.saved_diff.pending {
                Some((v, since)) if v == version && now - since >= SETTLE => {}
                Some((v, _)) if v == version => return,
                _ => {
                    t.saved_diff.pending = Some((version, now));
                    return;
                }
            }
        }

        t.saved_diff.pending = None;
        let inputs = self.changes_inputs(version);
        let t = self.tile_mut();
        t.saved_diff.job_version = version;
        t.saved_diff.job = Some(Job::spawn("changes", move || work(inputs)));
    }

    /// What the job needs, taken from the tile now.
    fn changes_inputs(&self, version: u64) -> Inputs {
        let t = self.tile();
        let p = &t.project;
        let dir = p.dir.clone();
        let saved = if dir.join(WCE_FILE).exists() { dir.join(WCE_FILE) } else { dir.join(TED_FILE) };
        let mut notes = vec![];
        if t.converted_on_open {
            notes.push("what was converted as the tile opened (its exclusion polygons): the next save writes it".to_owned());
        }

        let combined = p.is_combined();
        if combined {
            notes.push("the ground: a combined project's maps are made from its terrain layers, not compared".to_owned());
        }

        let height = p.height.as_ref().filter(|_| !combined && t.height_differs()).map(|hf| HeightNow {
            v: (0..hf.height()).flat_map(|y| (0..hf.width()).map(move |x| (x, y))).map(|(x, y)| hf.metres(x, y)).collect(),
            w: hf.width(),
            h: hf.height(),
            min: t.saved_diff.saved_height_range.map_or_else(|| hf.min_height(), |r| r.0),
            scale: t.saved_diff.saved_height_range.map_or_else(|| hf.scale(), |r| r.1),
            place: [p.mpp_x(), p.mpp_z(), -p.border_m(), -p.border_m()],
        });
        let blend = p
            .blend
            .as_ref()
            .filter(|_| !combined && t.blend_differs())
            .map(|b| (b.weights().to_vec(), b.width(), b.height(), place(t, b.width(), b.height())));
        let ground = p
            .ground
            .as_ref()
            .filter(|_| !combined && t.ground_differs())
            .map(|g| (g.rgba(), g.width(), g.height(), place(t, g.width(), g.height())));
        Inputs {
            version,
            saved,
            dir,
            stage: t.saved_diff.stage_maps.clone(),
            baseline: t.saved_diff.saved_text.clone().unwrap_or_else(|| p.scene.origin_shared()),
            text: p.scene.save(),
            unit: p.unit_scale,
            height,
            blend,
            ground,
            notes,
        }
    }

    fn finish_changes_job(&mut self) {
        let t = self.tile_mut();
        let Some(job) = t.saved_diff.job.as_ref() else { return };
        match job.poll() {
            JobPoll::Running => {}
            JobPoll::Done(Ok(r)) => {
                t.saved_diff.job = None;
                t.saved_diff.error = None;
                t.saved_diff.picked = None;
                t.saved_diff.report = Some(Arc::new(r));
            }

            JobPoll::Done(Err(e)) => {
                t.saved_diff.job = None;
                t.saved_diff.error = Some((t.saved_diff.job_version, e));
            }

            JobPoll::Failed => {
                t.saved_diff.job = None;
                t.saved_diff.error = Some((t.saved_diff.job_version, "the comparison stopped (see the log)".to_owned()));
            }
        }
    }

    /// The changes as the list shows them now.
    #[must_use]
    pub fn changes_view(&self) -> ChangesView {
        if !Document::modified(self) {
            return ChangesView::None;
        }

        let version = self.history.version();
        let c = &self.tile().saved_diff;
        if let Some((v, e)) = &c.error
            && *v == version
        {
            return ChangesView::Failed(e.clone());
        }

        match &c.report {
            Some(r) if r.version == version && c.job.is_none() => ChangesView::Ready(r.clone()),
            r => ChangesView::Working(r.clone()),
        }
    }

    /// Asks for the changes (the list is open) or lets them go.
    pub fn want_changes(&mut self, on: bool) {
        let c = &mut self.tile_mut().saved_diff;
        c.wanted = on;
        if !on {
            c.picked = None;
        }
    }

    /// Picks an item (the list's number; past the elements, the ground regions) to mark bigger.
    pub fn pick_change(&mut self, k: Option<usize>) {
        self.tile_mut().saved_diff.picked = k;
    }

    /// Waits for the comparison of the tile as it is now (scripts, tests): `Err` when it failed.
    ///
    /// # Errors
    ///
    /// The saved files did not read.
    pub fn changes_now(&mut self) -> Result<Option<Arc<ChangesReport>>, String> {
        if !Document::modified(self) {
            return Ok(None);
        }

        let version = self.history.version();
        if let Some(r) = self.tile().saved_diff.report.as_ref().filter(|r| r.version == version) {
            return Ok(Some(r.clone()));
        }

        let r = work(self.changes_inputs(version))?;
        let r = Arc::new(r);
        let c = &mut self.tile_mut().saved_diff;
        c.job = None;
        c.error = None;
        if c.report.as_ref().is_some_and(|old| old.items.len() + old.ground.len() != r.items.len() + r.ground.len()) {
            c.picked = None;
        }

        c.report = Some(r.clone());
        Ok(Some(r))
    }

    /// The element of the scene a listed change stands for now (`None`: a removed one, or the list is not of the tile as it is).
    #[must_use]
    pub fn change_element(&self, item: &ChangeItem) -> Option<usize> {
        element_at(self.tile().tscene().doc(), item.path.as_deref()?)
    }

    /// Whether a listed change can be put back, and if not why.
    pub fn change_revertible(item: &ChangeItem) -> Result<(), &'static str> {
        // A setting's or a container's revert puts back values only (the rest of a container is listed apart).
        let values_only =
            item.settings || matches!(item.type_.as_str(), "LayerInstance" | "UserInstanceGroup" | "INSTANCE_GROUP" | "SCENE_GRAPH");
        if item.kind == Kind::Changed && values_only && item.attrs.iter().any(|a| a.old.is_none()) {
            return Err("it has values the saved tile does not: they can't be taken away here");
        }

        // Out of a group that is removed now: it goes back with the group.
        if item.kind == Kind::Moved && item.parent_path.is_none() && item.inside.is_some() {
            return Err("the group it was in is removed: reverting the group puts it back");
        }

        Ok(())
    }

    /// Puts the list's item `k` back as it was saved: one undo entry. The list is the one of the tile as it is (`changes_view` Ready).
    /// A removed, moved or reordered element goes back in front of the one it was in front of; an added group that elements were moved
    /// into goes with them put back where they were, a removed one that elements were moved out of comes back with them taken from
    /// where they are.
    ///
    /// # Errors
    ///
    /// The list is not of the tile as it is now, no such item, it can't be put back (`change_revertible`), or the scene refused the edit.
    pub fn revert_change(&mut self, k: usize) -> Result<String, String> {
        let r = self.current_report()?;
        let items = r.items.len();
        if k >= items {
            let g = r.ground.get(k - items).ok_or("no such change")?.clone();
            return self.revert_ground(&r, &g);
        }

        let item = r.items[k].clone();
        Self::change_revertible(&item).map_err(str::to_owned)?;
        self.end_stroke();
        let label = format!("Revert {} {} ({})", item.type_, item.name, item.kind.label());
        let sc = self.tile().tscene();
        let at = |p: &Option<Vec<u32>>| p.as_deref().and_then(|p| element_at(sc.doc(), p));
        let live = || at(&item.path).ok_or("it is no longer there");
        let text = |it: &ChangeItem| it.old_text.as_deref().cloned().ok_or("no saved text");
        let back =
            |it: &ChangeItem| Ok::<_, &str>((at(&it.parent_path).ok_or("the layer it was in is no longer there")?, at(&it.before_path)));

        // What goes (with its values per variation) and what comes back where (a layer, in front of what), all at once.
        let mut remove = vec![];
        let mut insert: Vec<(usize, Option<usize>, Vec<u8>)> = vec![];
        let mut values = None;
        let members = r.items.iter().filter(|it| it.kind == Kind::Moved && it.inside == Some(k));
        match item.kind {
            Kind::Added => {
                remove.push(live()?);
                for m in members {
                    let (layer, before) = back(m)?;
                    insert.push((layer, before, text(m)?));
                }
            }

            Kind::Removed => {
                let (layer, before) = back(&item)?;
                insert.push((layer, before, text(&item)?));
                for m in members {
                    remove.push(at(&m.path).ok_or("an element moved out of it is no longer there")?);
                }
            }

            Kind::Moved => {
                let (layer, before) = back(&item)?;
                insert.push((layer, before, text(&item)?));
                remove.push(live()?);
            }

            Kind::Reordered => {
                let e = live()?;
                let (layer, before) = back(&item)?;
                insert.push((layer, before, sc.block_text(e)));
                remove.push(e);
            }

            // A layer, a group or a setting: its values.
            Kind::Changed if item.settings || item.old_text.is_none() || sc.is_layer(live()?) => values = Some(live()?),

            // The saved block in its place: in front of the element after it.
            Kind::Changed => {
                let e = live()?;
                let els = sc.doc().elements();
                let layer = els[e].parent.and_then(|w| els[w].parent).ok_or("it is in no layer")?;
                let kids = sc.children(layer);
                let next = kids.iter().skip_while(|&&c| c != e).skip(1).copied().find(|&c| els[c].name != VALUES);
                insert.push((layer, next, text(&item)?));
                remove.push(e);
            }
        }

        let mark = self.begin()?;
        let done = match values {
            Some(e) => {
                for a in &item.attrs {
                    if let Some(v) = &a.old {
                        self.tscene_mut().set_attr(e, &a.name, v);
                    }
                }

                Ok(())
            }

            None => self.tscene_mut().splice_elements(&remove, &insert),
        };
        if let Err(e) = done {
            return self.rolled_back(mark, e);
        }

        self.push_splice_structure(label.clone(), mark, vec![], vec![]);
        Ok(label)
    }

    /// The list of the tile as it is now.
    fn current_report(&self) -> Result<Arc<ChangesReport>, String> {
        match self.changes_view() {
            ChangesView::Ready(r) => Ok(r),
            ChangesView::None => Err("no changes since the last save".to_owned()),
            _ => Err("the list is being made again: try once it shows".to_owned()),
        }
    }

    /// A ground region back as it was saved: one undo entry (the landscape items on it follow the heights, as with a brush).
    fn revert_ground(&mut self, r: &ChangesReport, g: &GroundChange) -> Result<String, String> {
        self.end_stroke();
        let label = format!("Revert the {} of a region", g.map.label());
        match g.map {
            MapKind::Height => {
                let saved = r.maps.height.as_ref().ok_or("the saved heights are not kept")?;
                let moved = self.tile_mut().restore_heights(&g.region, saved)?;
                self.history.push(Box::new(HeightFillCommand { name: label.clone(), first: true, moved }));
            }

            MapKind::Blend => {
                let saved = r.maps.blend.as_ref().ok_or("the saved blend map is not kept")?;
                let b = self.tile_mut().project.blend.as_mut().ok_or("the blend map is not read")?;
                b.begin_edit()?;
                let (w, h) = (b.width(), b.height());
                for (x, y) in region_pixels(&g.region, w, h) {
                    b.set_pixel(x, y, saved.pixel(x, y));
                }

                b.end_edit();
                self.tile_mut().project.blend_dirty = true;
                self.history.push(Box::new(BlendFillCommand { name: label.clone(), first: true }));
            }

            MapKind::Ground => {
                let saved = r.maps.ground.as_ref().ok_or("the saved ground types are not kept")?;
                let m = self.tile_mut().project.ground.as_mut().ok_or("the ground type map is not read")?;
                m.begin_edit()?;
                let (w, h) = (m.width(), m.height());
                for (x, y) in region_pixels(&g.region, w, h) {
                    m.set_rgb(x, y, saved.rgb(x, y));
                }

                m.end_edit();
                self.tile_mut().project.ground_dirty = true;
                self.history.push(Box::new(GroundFillCommand { name: label.clone(), first: true }));
            }
        }

        Ok(label)
    }
}

impl Tile {
    /// The item picked in the list (`pick_change`).
    #[must_use]
    pub fn changes_picked(&self) -> Option<usize> {
        self.saved_diff.picked
    }

    /// The heights of a region back to `saved` (all of the map's, scene units); the landscape instances on it move with the ground.
    fn restore_heights(&mut self, region: &MapRegion, saved: &[f64]) -> Result<Vec<Follow>, String> {
        let p = &self.project;
        let hf = p.height.as_ref().ok_or("the tile has no height map")?;
        let (w, h) = (hf.width(), hf.height());
        if saved.len() != (w * h) as usize {
            return Err("the height map changed size".to_owned());
        }

        let (mx, mz, b) = (p.mpp_x() as f32, p.mpp_z() as f32, p.border_m() as f32);
        let (x0, y0, x1, y1) = region.rect;
        let (lo, hi) = ([x0 as f32 * mx - b - 1.0, y0 as f32 * mz - b - 1.0], [x1 as f32 * mx - b + 1.0, y1 as f32 * mz - b + 1.0]);
        let cands = self
            .instances
            .iter()
            .copied()
            .filter(|&e| self.placement(e) == Placement::Landscape)
            .filter_map(|e| {
                let q = self.world_position(e);
                (q.x >= lo[0] && q.x <= hi[0] && q.z >= lo[1] && q.z <= hi[1]).then(|| (e, q.x, q.z, self.terrain_height(q.x, q.z)))
            })
            .collect::<Vec<_>>();

        let hf = self.project.height.as_mut().expect("checked above");
        hf.begin_edit()?;
        for (x, y) in region_pixels(region, w, h) {
            let v = saved[(y * w + x) as usize];
            if (hf.metres(x, y) - v).abs() > 1e-9 {
                hf.set_metres(x, y, v)?;
            }
        }

        hf.end_edit();
        self.project.height_dirty = true;
        self.polygons_dirty = true;
        let mut moved = vec![];
        for (e, cx, cz, before) in cands {
            let dh = self.terrain_height(cx, cz) - before;
            if dh.abs() < 1e-6 {
                continue;
            }

            let Some(old) = self.tscene().position(e) else { continue };
            let after = self.local_for_world_y(e, f64::from(self.world_position(e).y) + f64::from(dh));
            let before_text = self.tscene().get(e, "position");
            self.project.scene.set_position(e, after);
            moved.push(Follow { elem: e, before: old, after, before_text });
        }

        for f in &moved {
            self.index_edited(f.elem);
        }

        Ok(moved)
    }

    /// The layer was cleared (a publish): the marks went with it, drawn again at the next update.
    pub(crate) fn changes_layer_cleared(&mut self) {
        self.saved_diff.entity = 0;
        self.saved_diff.drawn = None;
    }

    /// The changes' marks taken off (another tool is in front): back at the next update.
    pub fn hide_changes(&mut self, scene: &mut RenderScene) {
        self.show_changes(scene, None);
    }

    /// The marks of a list (none: taken off), drawn again only when the list or the pick changed: a post over each changed element (where
    /// a removed or moved one was, too: a line joins a moved one's two places) and each ground region's outline, all seen through what is
    /// in front.
    fn show_changes(&mut self, scene: &mut RenderScene, report: Option<&ChangesReport>) {
        let key = report.map(|r| (std::ptr::from_ref(r) as usize, self.saved_diff.picked));
        if self.saved_diff.drawn == key && (report.is_none() || self.saved_diff.entity != 0) {
            return;
        }

        if self.saved_diff.entity != 0 {
            scene.remove(self.saved_diff.entity);
            self.saved_diff.entity = 0;
        }

        self.saved_diff.drawn = key;
        let Some(r) = report else { return };
        let o = self.change_marks(r, self.saved_diff.picked);
        if !o.lines.is_empty() || !o.triangles.is_empty() {
            self.saved_diff.entity = scene.add(self.layer, Float4x4::IDENTITY, Payload::Overlay(o), self.source(TERRAIN));
        }
    }

    fn change_marks(&self, r: &ChangesReport, picked: Option<usize>) -> Overlay {
        let mut o = Overlay { depth_test: false, pickable: false, ..Default::default() };
        let ground = |x: f32, z: f32| Float3::new(x, self.terrain_height(x, z), z);
        let post = |o: &mut Overlay, at: [f32; 2], c: [f32; 3], big: bool| {
            let (h, s) = if big { (40.0, 6.0) } else { (14.0, 2.5) };
            let g = ground(at[0], at[1]);
            let col = overlay_colour(c[0], c[1], c[2], 0.95);
            o.line(g, g + Float3::new(0.0, h, 0.0), col);
            let top = g + Float3::new(0.0, h, 0.0);
            let d = [Float3::new(s, 0.0, 0.0), Float3::new(0.0, 0.0, s), Float3::new(-s, 0.0, 0.0), Float3::new(0.0, 0.0, -s)];
            for k in 0..4 {
                o.line(top + d[k], top + d[(k + 1) % 4], col);
                o.line(g + d[k], g + d[(k + 1) % 4], col);
            }
        };
        for (k, it) in r.items.iter().enumerate().filter(|(k, it)| !it.heights_only || picked == Some(*k)) {
            let c = kind_colour(it.kind);
            let big = picked == Some(k);
            if let Some(at) = it.at {
                post(&mut o, at, c, big);
            }

            if let Some(was) = it.was {
                let faded = [c[0] * 0.6, c[1] * 0.6, c[2] * 0.6];
                post(&mut o, was, if it.kind == Kind::Removed { c } else { faded }, big);
                if let Some(at) = it.at {
                    let lift = Float3::new(0.0, 3.0, 0.0);
                    o.line(ground(was[0], was[1]) + lift, ground(at[0], at[1]) + lift, overlay_colour(c[0], c[1], c[2], 0.8));
                }
            }
        }

        // The regions: the outline of their blocks (the edges no other block of theirs shares).
        let p = &self.project;
        for (k, g) in r.ground.iter().enumerate() {
            let big = picked == Some(r.items.len() + k);
            let col = overlay_colour(GROUND_COLOUR[0], GROUND_COLOUR[1], GROUND_COLOUR[2], if big { 1.0 } else { 0.75 });
            let (w, h) = match g.map {
                MapKind::Height => p.height.as_ref().map(|f| (f.width(), f.height())),
                MapKind::Blend => p.blend.as_ref().map(|f| (f.width(), f.height())),
                MapKind::Ground => p.ground.as_ref().map(|f| (f.width(), f.height())),
            }
            .unwrap_or((1, 1));
            let at = match g.map {
                MapKind::Height => [p.mpp_x(), p.mpp_z(), -p.border_m(), -p.border_m()],
                _ => place(self, w, h),
            };
            let bs = wce_tile::changes::BLOCK;
            let bw = w.div_ceil(bs);
            let set: std::collections::HashSet<u32> = g.region.blocks.iter().copied().collect();
            let m = |px: u32, py: u32| ((f64::from(px) * at[0] + at[2]) as f32, (f64::from(py) * at[1] + at[3]) as f32);
            let lift = Float3::new(0.0, if big { 0.6 } else { 0.3 }, 0.0);
            let edge = |o: &mut Overlay, a: (u32, u32), b: (u32, u32)| {
                let ((ax, az), (bx, bz)) = (m(a.0.min(w), a.1.min(h)), m(b.0.min(w), b.1.min(h)));
                // In steps of about 4 m, so that it lies on the ground.
                let n = (((bx - ax).hypot(bz - az) / 4.0).ceil() as usize).max(1);
                for s in 0..n {
                    let (t0, t1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
                    let p0 = ground(ax + (bx - ax) * t0, az + (bz - az) * t0) + lift;
                    let p1 = ground(ax + (bx - ax) * t1, az + (bz - az) * t1) + lift;
                    o.line(p0, p1, col);
                }
            };
            for &blk in &g.region.blocks {
                let (bx, by) = (blk % bw, blk / bw);
                let (x0, y0, x1, y1) = (bx * bs, by * bs, (bx + 1) * bs, (by + 1) * bs);
                let has = |dx: i64, dy: i64| {
                    let (x, y) = (i64::from(bx) + dx, i64::from(by) + dy);
                    x >= 0 && y >= 0 && x < i64::from(bw) && set.contains(&((y as u32) * bw + x as u32))
                };
                if !has(0, -1) {
                    edge(&mut o, (x0, y0), (x1, y0));
                }

                if !has(0, 1) {
                    edge(&mut o, (x0, y1), (x1, y1));
                }

                if !has(-1, 0) {
                    edge(&mut o, (x0, y0), (x0, y1));
                }

                if !has(1, 0) {
                    edge(&mut o, (x1, y0), (x1, y1));
                }
            }
        }

        o
    }

    /// Whether the heights may differ from the saved map (as a save decides to write it).
    pub(crate) fn height_differs(&self) -> bool {
        self.project.height_dirty || self.height_modified() || self.png_on_disk_edited
    }

    pub(crate) fn blend_differs(&self) -> bool {
        self.project.blend_dirty || self.blend_modified() || self.blend_on_disk_edited
    }

    pub(crate) fn ground_differs(&self) -> bool {
        self.project.ground_dirty || self.ground_modified() || self.ground_on_disk_edited
    }
}
