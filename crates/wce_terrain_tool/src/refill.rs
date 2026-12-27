//! A kit map's tiles after its tile map, climates or explicit tiles change (docs/plans/terrain_editor.md, Phase 4; terrain_finish.md,
//! Phase 2): the model's layers are taken as they are on the UI thread and the shown placements repaired on a worker, the tiles at the
//! edit alone chosen again (`wce_tile`'s `battle_map::fill::local`); BOB's own fill of the whole map, which draws from one random
//! sequence in row order and so changes every tile after a painted cell, on demand (`terrain_refill_bob`). An undo gives the placements
//! that were shown with those images back. The chunks whose placements differ are built again with a frame over the new placements; the
//! old ones stay shown until then.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use wce_foundation::worker::{Poll, Worker};
use wce_scene::render_scene::DocumentId;
use wce_terrain::cells::CellLayer;
use wce_terrain::explicit::ExplicitTiles;
use wce_terrain::{LayerRole, LfRole};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::document::KitFill;
use wce_tile::battle_map::context::{LfField, MapPlacement, PlacedMap};
use wce_tile::battle_map::fill::{MapImages, no_tile};
use wce_tile::battle_map::placed_cells::{ListChange, change_between};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_tile::battle_map::tile_list::TileList;
use wce_tile::battle_map::tile_map::TileMap;
use wce_tile::battle_map::{bare_cells, fill_list, repair_at, repair_list, repair_shipped};
use wce_tile_editor::tile_document::context::{CHUNK, ChunkKey, Frame, cache};

/// A fill done.
pub struct Done {
    pub doc: DocumentId,
    pub map: Arc<PlacedMap>,
    pub frame: Arc<Frame>,

    /// The chunks whose placements differ from the shown ones'.
    pub changed: Vec<ChunkKey>,
    pub secs: f64,

    /// BOB's messages ("Failed to find tile for point ...").
    pub messages: Vec<String>,
    pub fill: Option<KitFill>,
}

/// What a fill reads of a map's model.
#[derive(Default)]
pub struct FillInputs {
    w: u32,
    h: u32,
    tiles: Arc<Vec<[u8; 3]>>,
    climate: Option<Arc<Vec<[u8; 3]>>>,
    explicit: Option<Arc<str>>,
    lf: Option<LfField>,

    /// A built map's battle field edited by the placement: the placements are its, no fill.
    list: Option<TileList>,

    /// A built map painted by the cell (`built::painted`): its placements are the game's, only the painted cells' change.
    shipped: bool,

    /// A kit map's own placements, when its folder keeps some (`attila::PLACEMENTS`).
    kept: Option<TileList>,

    /// The game's own placements of a battle map the packs have too, what it opens with when its folder keeps none.
    game: Option<TileList>,
}

/// A model's layers as they are at a moment: the inputs of a fill are read from them away from the UI (three million cells' colours).
struct Snapshot {
    tiles: CellLayer,
    climate: Option<CellLayer>,
    explicit: Option<ExplicitTiles>,
    inputs: FillInputs,
}

impl Snapshot {
    fn read(self) -> FillInputs {
        let explicit = self.explicit.map(|x| x.write().iter().map(|&c| char::from(c)).collect::<String>().into());
        FillInputs { tiles: Arc::new(rgb(&self.tiles)), climate: self.climate.as_ref().map(|c| Arc::new(rgb(c))), explicit, ..self.inputs }
    }
}

/// The inputs of a fill, or what to read them from.
enum Asked {
    Read(Box<FillInputs>),
    Unread(Box<Snapshot>),
}

impl Asked {
    fn read(self) -> FillInputs {
        match self {
            Self::Read(i) => *i,
            Self::Unread(s) => s.read(),
        }
    }
}

impl FillInputs {
    /// The model's tile map, climates, explicit tiles and LF as they are (none without a tile map).
    pub fn of(m: &wce_terrain::MapModel) -> Option<Self> {
        Self::asked(m).map(Asked::read)
    }

    fn asked(m: &wce_terrain::MapModel) -> Option<Asked> {
        let lf_of = |m: &wce_terrain::MapModel| {
            m.lf(LfRole::Land).map(|f| {
                // The model's own samples (shared: no copy).
                LfField::shared(f.get().grid().clone())
            })
        };

        if let Some(list) = m.tile_list.as_ref().filter(|_| m.built && !wce_terrain_io::built::painted(m)) {
            let l = list.get();
            return Some(Asked::Read(Box::new(Self {
                w: l.battle_size[0],
                h: l.battle_size[1],
                tiles: Arc::default(),
                climate: None,
                explicit: None,
                lf: lf_of(m),
                list: Some(l.clone()),
                shipped: false,
                kept: None,
                game: None,
            })));
        }

        let tiles = m.layer(&LayerRole::TileMap).map(|l| l.get())?;
        let (w, h) = (tiles.width(), tiles.height());
        let climate = m.layer(&LayerRole::Climate).map(|l| l.get()).filter(|l| l.width() == w && l.height() == h).cloned();
        let inputs = Self {
            w,
            h,
            tiles: Arc::default(),
            climate: None,
            explicit: None,
            lf: lf_of(m),
            list: None,
            shipped: m.built,
            kept: wce_terrain_io::attila::kept_placements(m),
            game: None,
        };
        let explicit = m.explicit.as_ref().map(|x| x.get().clone());
        Some(Asked::Unread(Box::new(Snapshot { tiles: tiles.clone(), climate, explicit, inputs })))
    }

    fn images(&self) -> MapImages<'_> {
        MapImages {
            width: self.w,
            height: self.h,
            tile_map: &self.tiles,
            climate_map: self.climate.as_deref().map(Vec::as_slice),
            explicit_tiles: self.explicit.as_deref(),
            // The LF from `self.lf`, read by the fill's LF step under its lock.
            lf: None,
            lf_u16: None,
            // The header only: the placements are the same.
            campaign: false,
        }
    }

    /// The placements as the view takes them, and the fill the document keeps.
    fn shown(&self, db: &TileDatabase, name: &str, list: TileList, local: bool) -> (PlacedMap, KitFill) {
        let map = PlacedMap::from_tile_list(name, &list, db, self.lf.clone());
        (map, self.fill(Arc::new(list), self.images_key(), local, None))
    }

    /// The fill the document keeps of a list made for these images.
    fn fill(&self, list: Arc<TileList>, key: u64, local: bool, bare: Option<Arc<Vec<usize>>>) -> KitFill {
        KitFill { list, tiles: self.tiles.clone(), climates: self.climate.clone(), explicit: self.explicit.clone(), bare, key, local }
    }

    /// The game's own placements of a [`Self::shipped`] map as it opens: the fill the document keeps.
    pub fn shipped_fill(&self, list: &TileList) -> KitFill {
        self.fill(Arc::new(list.clone()), self.images_key(), true, None)
    }

    /// The game's own placements for a map to open with (`packs`: the packs' tile map of it; none: BOB's fill), unless its folder says
    /// which it has.
    pub fn with_game(mut self, m: &wce_terrain::MapModel, packs: impl FnOnce() -> Option<TileMap>) -> Self {
        if !wce_terrain_io::attila::says_placements(m) {
            self.game = packs().and_then(|t| t.list_to_repair()).filter(|l| l.battle_size == [self.w, self.h]);
        }

        self
    }

    /// Whether [`Self::fill_cached`] gives the game's own placements.
    pub fn opens_with_the_games(&self) -> bool {
        self.kept.is_none() && self.game.is_some()
    }

    /// The map's fill as it opens: its own placements when its folder keeps some, else the game's, else BOB's, from the cache when the same inputs were
    /// filled before (a kit campaign map's fill is half a minute on one thread) or filled and kept there. The placements, the messages,
    /// whether they came from the cache, and the fill (none for a built map).
    pub fn fill_cached(&self, db: &TileDatabase, name: &str) -> (PlacedMap, Vec<String>, bool, Option<KitFill>) {
        if let Some(list) = &self.list {
            return (PlacedMap::from_tile_list(name, list, db, self.lf.clone()), vec![], false, None);
        }

        if let Some(list) = self.kept.as_ref().or(self.game.as_ref()) {
            let (list, messages) = repair_list(db, &self.images(), self.lf.as_ref(), list, &[]);
            let (map, fill) = self.shown(db, name, list, true);
            return (map, messages, false, Some(fill));
        }

        let dir = fill_cache_dir();
        let key = self.key(db);
        let (list, messages, cached) = match read_fill(&dir, key) {
            Some((list, messages)) => (list, messages, true),
            None => {
                let (list, messages) = fill_list(db, &self.images(), self.lf.as_ref());
                if let Err(e) = write_fill(&dir, key, &list, &messages) {
                    wce_foundation::log::info(format!("{name}: its fill not cached: {e}"));
                }

                (list, messages, false)
            }
        };
        let (map, fill) = self.shown(db, name, list, false);
        (map, messages, cached, Some(fill))
    }

    /// What the placements depend on besides the LF, for the fills an undo comes back to.
    fn images_key(&self) -> u64 {
        let mut h = cache::hash(0xCBF2_9CE4_8422_2325, &[self.w, self.h].map(u32::to_le_bytes).concat());
        h = cache::hash(h, self.tiles.as_flattened());
        h = cache::hash(h, self.climate.as_deref().map_or(&[][..], |c| c.as_flattened()));
        cache::hash(h, self.explicit.as_deref().unwrap_or_default().as_bytes())
    }

    /// What a fill depends on: the cells' colours, the climates, the explicit tiles, the LF's samples and the tile database.
    fn key(&self, db: &TileDatabase) -> u64 {
        let mut h = cache::hash(0xCBF2_9CE4_8422_2325, FILL_MAGIC);
        h = cache::hash(h, &FILL_VERSION.to_le_bytes());
        h = cache::hash(h, &[self.w, self.h].map(u32::to_le_bytes).concat());
        h = cache::hash(h, self.tiles.as_flattened());
        h = cache::hash(h, self.climate.as_deref().map_or(&[][..], |c| c.as_flattened()));
        h = cache::hash(h, self.explicit.as_deref().unwrap_or_default().as_bytes());
        h = cache::hash(h, format!("{db:?}").as_bytes());
        // The LF a word at a time (190 million samples on main_attila).
        if let Some(lf) = &self.lf {
            let v = lf.values.read();
            let mut x = h ^ u64::from(lf.w) << 32 ^ u64::from(lf.h);
            for c in v.chunks(4) {
                let word = c.iter().enumerate().fold(0u64, |a, (k, &s)| a | u64::from(s) << (16 * k));
                x = (x ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
            }
            h = cache::hash(h, &x.to_le_bytes());
        }
        h
    }
}

const FILL_MAGIC: &[u8; 7] = b"WCEFILL";
// 1: the first.
const FILL_VERSION: u16 = 1;

/// How many fills the cache keeps (the newest; a campaign map's is about 10 MB).
const FILL_KEEP: usize = 8;

/// Where the fills are kept.
fn fill_cache_dir() -> std::path::PathBuf {
    wce_foundation::settings::Paths::standard().cache_dir().join("map_fill")
}

fn fill_path(dir: &std::path::Path, key: u64) -> std::path::PathBuf {
    dir.join(format!("{key:016x}.fill"))
}

/// A kept fill: its battle field and BOB's messages.
fn read_fill(dir: &std::path::Path, key: u64) -> Option<(TileList, Vec<String>)> {
    let bytes = std::fs::read(fill_path(dir, key)).ok()?;
    let rest = bytes.strip_prefix(FILL_MAGIC.as_slice())?;
    let (version, rest) = rest.split_first_chunk::<2>()?;
    let (len, rest) = rest.split_first_chunk::<8>()?;
    if u16::from_le_bytes(*version) != FILL_VERSION {
        return None;
    }
    let (list, messages) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*len)).ok()?)?;
    let list = TileList::parse(list).ok()?;
    let messages = std::str::from_utf8(messages).ok()?.lines().map(str::to_owned).collect();
    Some((list, messages))
}

/// Keeps a fill (through a temporary file), when its battle field reads back the same; drops the cache's older ones past the newest few.
fn write_fill(dir: &std::path::Path, key: u64, list: &TileList, messages: &[String]) -> Result<(), String> {
    let bytes = list.write();
    if TileList::parse(&bytes).as_ref() != Ok(list) {
        return Err("its battle field does not read back the same".to_owned());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut out = FILL_MAGIC.to_vec();
    out.extend(FILL_VERSION.to_le_bytes());
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
    out.extend(messages.join("\n").bytes());
    let (to, tmp) = (fill_path(dir, key), dir.join(format!("{key:016x}.fill.{}.tmp", std::process::id())));
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;

    let mut fills: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "fill"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    fills.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in fills.into_iter().skip(FILL_KEEP) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// What a fill again reads.
struct Inputs {
    doc: DocumentId,
    name: String,
    db: Arc<TileDatabase>,
    fill: FillInputs,
    old: Arc<PlacedMap>,

    /// The fill shown (none: BOB's is asked for, or there is none yet).
    shown: Option<KitFill>,

    /// The fills shown before, to come back to.
    before: Arc<std::sync::Mutex<Memory>>,
    frame: Arc<Frame>,

    /// A campaign's roads at its start: the view's road tiles at their levels (the document's map keeps the kit's).
    roads: Option<Arc<wce_terrain_io::attila::roads::CampaignRoads>>,
}

/// The fills an open map was shown with, the newest last.
#[derive(Default)]
struct Memory {
    doc: DocumentId,
    fills: Vec<KitFill>,
}

/// How many placements the memory keeps in all (24 bytes each: about 300 MB, 30 of a campaign map's fills).
const MEMORY: usize = 13_000_000;

impl Memory {
    fn find(&self, key: u64) -> Option<KitFill> {
        self.fills.iter().rev().find(|f| f.key == key).cloned()
    }

    fn keep(&mut self, fill: &KitFill) {
        self.fills.retain(|f| f.key != fill.key);
        self.fills.push(fill.clone());
        let mut n: usize = self.fills.iter().map(|f| f.list.placements.len()).sum();
        while n > MEMORY && self.fills.len() > 1 {
            n -= self.fills.remove(0).list.placements.len();
        }
    }
}

#[derive(Default)]
pub struct Refill {
    before: Arc<std::sync::Mutex<Memory>>,

    worker: Option<Worker<Done>>,

    /// Another edit came while one ran: fill again when it is done.
    pub again: bool,
    since: Option<Instant>,
}

/// A cell layer's colours, row by row (RGB).
fn rgb(l: &CellLayer) -> Vec<[u8; 3]> {
    l.cells()
        .iter()
        .map(|&i| {
            let c = l.palette()[usize::from(i)];
            [c[0], c[1], c[2]]
        })
        .collect()
}

/// A placement as the comparison of two fills sees it.
fn same(a: &MapPlacement, b: &MapPlacement) -> bool {
    a.location == b.location
        && a.variation == b.variation
        && a.x == b.x
        && a.y == b.y
        && a.rotation == b.rotation
        && a.flipped == b.flipped
        && a.climate == b.climate
}

/// The chunks to build again after a fill: those whose placements (by origin cell) differ, and every chunk the old and new placements of
/// those reach into (the cells a tile covers are its: the ground under them changes with it).
fn changed_chunks(old: &PlacedMap, new: &PlacedMap) -> Vec<ChunkKey> {
    let (a, b) = (by_chunk(old), by_chunk(new));
    let all = a.keys().chain(b.keys()).copied().collect();
    changed_among(all, (old, &a), (new, &b))
}

/// The placements by the chunk of their origin.
type ByChunk = HashMap<ChunkKey, Vec<usize>>;

fn by_chunk(m: &PlacedMap) -> ByChunk {
    let mut out = ByChunk::new();
    for (i, p) in m.placements.iter().enumerate() {
        out.entry(chunk_of(p)).or_default().push(i);
    }

    out
}

fn chunk_of(p: &MapPlacement) -> ChunkKey {
    (p.x.div_euclid(CHUNK), p.y.div_euclid(CHUNK))
}

/// [`changed_chunks`] where only the placements that start in the chunks `keys` can differ.
fn changed_among(keys: Vec<ChunkKey>, (old, a): (&PlacedMap, &ByChunk), (new, b): (&PlacedMap, &ByChunk)) -> Vec<ChunkKey> {
    let differ: Vec<ChunkKey> = keys
        .into_iter()
        .filter(|k| {
            let (pa, pb) = (a.get(k).map_or(&[][..], Vec::as_slice), b.get(k).map_or(&[][..], Vec::as_slice));
            pa.len() != pb.len() || pa.iter().zip(pb).any(|(&i, &j)| !same(&old.placements[i], &new.placements[j]))
        })
        .collect();

    let mut out = differ.clone();
    for k in &differ {
        let rects = a
            .get(k)
            .into_iter()
            .flatten()
            .map(|&i| old.placements[i].rect())
            .chain(b.get(k).into_iter().flatten().map(|&j| new.placements[j].rect()));
        for r in rects {
            for cy in r[1].div_euclid(CHUNK)..=(r[3] - 1).div_euclid(CHUNK) {
                for cx in r[0].div_euclid(CHUNK)..=(r[2] - 1).div_euclid(CHUNK) {
                    out.push((cx, cy));
                }
            }
        }
    }

    out.sort_unstable();
    out.dedup();
    out
}

/// The cells (their indices) whose colours differ, in order.
fn cells_that_differ(a: &[[u8; 3]], b: &[[u8; 3]], width: u32) -> Vec<usize> {
    let w = width.max(1) as usize;
    // A row at a time: nearly all of them are the same.
    let rows = a.chunks(w).zip(b.chunks(w)).enumerate().filter(|(_, (a, b))| a != b);
    rows.flat_map(|(y, (a, b))| (0..w.min(a.len())).filter(move |&x| a[x] != b[x]).map(move |x| y * w + x)).collect()
}

/// The cells under the lines of `explicit_tiles.txt` that only one of the two texts has.
fn explicit_that_differ(i: &Inputs, was: Option<&str>) -> Vec<usize> {
    use std::collections::HashSet;
    let lines = |t: Option<&str>| -> HashSet<String> { t.unwrap_or_default().lines().map(|l| l.trim().to_owned()).collect() };
    let (a, b) = (lines(was), lines(i.fill.explicit.as_deref()));
    let mut out = vec![];
    for line in a.symmetric_difference(&b) {
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        let [x, y, path, ..] = parts[..] else { continue };
        let (Ok(x), Ok(y)) = (x.parse::<u32>(), y.parse::<u32>()) else { continue };
        // Whichever way it is turned.
        let size = crate::explicit_tiles::tile_size(&i.db, path).map_or(1, |s| s.0.max(s.1).max(1) as u32);
        for cy in y..(y + size).min(i.fill.h) {
            out.extend((x..(x + size).min(i.fill.w)).map(|cx| (cy * i.fill.w + cx) as usize));
        }
    }
    out
}

/// The new list of a small edit, what it changed of the shown one, and the cells no tile fits.
fn list_at_edit(i: &Inputs, shown: &KitFill, key: u64) -> Option<(KitFill, ListChange)> {
    // The same images as before: that fill again.
    let known = i.before.lock().ok().and_then(|m| m.find(key));
    let bare_of = |f: &KitFill| {
        f.bare.clone().unwrap_or_else(|| {
            let images = MapImages { tile_map: &f.tiles, ..i.fill.images() };
            Arc::new(bare_cells(&i.db, &images, &f.list))
        })
    };
    if let Some(f) = known {
        let change = change_between(&shown.list, &f.list)?;
        let bare = Some(bare_of(&f));
        return Some((KitFill { bare, ..f }, change));
    }

    let mut beside = match (&shown.climates, &i.fill.climate) {
        (Some(a), Some(b)) if a.len() == b.len() => cells_that_differ(a, b, i.fill.w),
        (None, None) => vec![],
        _ => return None,
    };
    beside.extend(explicit_that_differ(i, shown.explicit.as_deref()));
    let changed = cells_that_differ(&shown.tiles, &i.fill.tiles, i.fill.w);
    let made = repair_at(&i.db, &i.fill.images(), i.fill.lf.as_ref(), &shown.list, &changed, &beside, i.fill.shipped)?;
    let (w, seen) = (i.fill.w, made.seen);
    let inside = |c: usize| {
        let (x, y) = (c as u32 % w, c as u32 / w);
        x >= seen[0] && y >= seen[1] && x < seen[2] && y < seen[3]
    };
    let mut bare: Vec<usize> = bare_of(shown).iter().copied().filter(|&c| !inside(c)).chain(made.bare).collect();
    bare.sort_unstable();
    Some((i.fill.fill(Arc::new(made.list), key, true, Some(Arc::new(bare))), made.change))
}

/// The fill after a small edit, made from what is shown: only the tiles at the edit, and what the view knows of them, are worked out
/// again. None when it takes the whole map ([`run`]).
fn run_at_edit(i: &Inputs, started: Instant) -> Option<Done> {
    let shown = i.shown.as_ref().filter(|_| i.fill.list.is_none())?;
    if shown.tiles.len() != i.fill.tiles.len() {
        return None;
    }

    let key = i.fill.images_key();
    i.before.lock().ok()?.keep(shown);
    let (fill, change) = list_at_edit(i, shown, key)?;

    // The list's indices as the placed map's, which leaves the shared geometries out.
    let placed = |list: &TileList, which: &[usize]| -> (Vec<usize>, Vec<usize>, usize) {
        let (mut n, mut which) = (0, which.iter().copied().peekable());
        let (mut at, mut of) = (vec![], vec![]);
        for (k, p) in list.placements.iter().enumerate() {
            let one = which.next_if_eq(&k).is_some();
            if p.flags & 0x700 != PlacedMap::GEOMETRY_ONLY {
                if one {
                    at.push(n);
                    of.push(k);
                }
                n += 1;
            }
        }
        (at, of, n)
    };
    let (gone, _, was) = placed(&shown.list, &change.gone);
    let (added, which, _) = placed(&fill.list, &change.added);
    let seen = &i.frame.map;
    if was != i.old.placements.len() || was != seen.placements.len() {
        return None;
    }

    let new = PlacedMap::some_of(&fill.list, &i.db, which.into_iter());
    let with = |m: &PlacedMap, new: &PlacedMap| m.changed(&gone, added.iter().copied().zip(new.placements.iter().cloned()));
    let mut map = with(&i.old, &new);
    map.lf.clone_from(&i.fill.lf);
    let map = Arc::new(map);
    // The view's, with the roads at the campaign's start.
    let view = match &i.roads {
        Some(r) => {
            let mut v = with(seen, &r.apply(&new).0);
            v.lf.clone_from(&i.fill.lf);
            Arc::new(v)
        }
        None => map.clone(),
    };
    let frame = i.frame.with_change(view, &gone, &added);
    let mut keys: Vec<ChunkKey> = gone.iter().map(|&k| chunk_of(&i.old.placements[k])).collect();
    keys.extend(added.iter().map(|&k| chunk_of(&map.placements[k])));
    keys.sort_unstable();
    keys.dedup();
    let changed = changed_among(keys, (&i.old, &i.frame.by_chunk), (&map, &frame.by_chunk));
    if let Ok(mut m) = i.before.lock() {
        m.keep(&fill);
    }

    let w = i.fill.w.max(1);
    let messages = fill.bare.iter().flat_map(|b| b.iter()).map(|&c| no_tile(c as u32 % w, c as u32 / w)).collect();
    Some(Done { doc: i.doc, map, frame: Arc::new(frame), changed, secs: started.elapsed().as_secs_f64(), messages, fill: Some(fill) })
}

fn run(i: Inputs) -> Done {
    let started = Instant::now();
    if let Some(done) = run_at_edit(&i, started) {
        return done;
    }

    let (mut map, messages, fill) = placements(&i);
    // What the fill does not make: the sea LF, the LF's metres (a campaign map's are its database's) and the climates past the kit's (the
    // packs' database's, as the map was opened with).
    map.sea_lf.clone_from(&i.old.sea_lf);
    (map.lf_height, map.vertical_offset) = (i.old.lf_height, i.old.vertical_offset);
    if i.old.climates.len() > map.climates.len() && i.old.climates.starts_with(&map.climates) {
        map.climates.clone_from(&i.old.climates);
    }
    let changed = changed_chunks(&i.old, &map);
    let map = Arc::new(map);
    let frame = Arc::new(i.frame.with_map(wce_terrain_editor::document::shown_placed(&map, i.roads.as_deref())));
    Done { doc: i.doc, map, frame, changed, secs: started.elapsed().as_secs_f64(), messages, fill }
}

/// The map's placements for its images as they are now: a built map's list, else those shown with the same images before, else the shown
/// ones repaired, else BOB's fill.
fn placements(i: &Inputs) -> (PlacedMap, Vec<String>, Option<KitFill>) {
    let Some(shown) = i.shown.as_ref().filter(|_| i.fill.list.is_none()) else {
        let (map, messages, _, fill) = i.fill.fill_cached(&i.db, &i.name);
        if let (Some(f), Ok(mut m)) = (&fill, i.before.lock()) {
            m.keep(f);
        }

        return (map, messages, fill);
    };

    let key = i.fill.images_key();
    let known = i.before.lock().ok().and_then(|mut m| {
        m.keep(shown);
        m.find(key)
    });
    let (list, messages) = match &known {
        // (A shipped map's ranges are made when it is written.)
        Some(f) if i.fill.shipped => ((*f.list).clone(), vec![]),
        // Repaired all the same: its LF ranges are of the LF then.
        Some(f) => repair_list(&i.db, &i.fill.images(), i.fill.lf.as_ref(), &f.list, &[]),
        None => {
            let same_size = shown.tiles.len() == i.fill.tiles.len();
            let changed: Vec<usize> = (0..i.fill.tiles.len()).filter(|&c| same_size && shown.tiles[c] != i.fill.tiles[c]).collect();
            let repair = if i.fill.shipped { repair_shipped } else { repair_list };
            repair(&i.db, &i.fill.images(), i.fill.lf.as_ref(), &shown.list, &changed)
        }
    };
    let (map, fill) = i.fill.shown(&i.db, &i.name, list, known.is_none_or(|f| f.local));
    if let Ok(mut m) = i.before.lock() {
        m.keep(&fill);
    }

    (map, messages, Some(fill))
}

impl Refill {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    /// The seconds the running fill has taken so far.
    pub fn elapsed(&self) -> Option<f64> {
        self.since.map(|t| t.elapsed().as_secs_f64())
    }

    /// Fills the document's map again on a worker (when one is running, once it is done): the tiles at its edits, or with `whole` all of
    /// them as BOB does. False when the map has no tile map to fill.
    pub fn request(&mut self, d: &MapDocument, doc: DocumentId, frame: Arc<Frame>, whole: bool) -> bool {
        wce_foundation::wce_prof!("terrain_tool.refill_request");
        if self.busy() {
            self.again = true;
            return true;
        }

        let Some(fill) = d.model().and_then(FillInputs::asked) else { return false };
        if let Ok(mut m) = self.before.lock()
            && m.doc != doc
        {
            *m = Memory { doc, fills: vec![] };
        }

        let inputs = Inputs {
            doc,
            name: d.placed.name.clone(),
            db: d.db.clone(),
            fill: FillInputs::default(),
            old: d.placed.clone(),
            shown: d.kit_fill.clone().filter(|_| !whole),
            before: self.before.clone(),
            frame,
            roads: d.start_roads(),
        };
        self.worker = Some(Worker::spawn("terrain fill", move || {
            let mut fill = fill.read();
            // The document's fill is newer than the list its folder was read with.
            fill.kept = None;
            run(Inputs { fill, ..inputs })
        }));
        self.since = Some(Instant::now());
        self.again = false;
        true
    }

    /// The fill, once done.
    pub fn poll(&mut self) -> Option<Result<Done, String>> {
        let done = match self.worker.as_ref()?.poll() {
            Poll::Running => return None,
            Poll::Done(d) => Ok(d),
            Poll::Failed => Err("the fill stopped (the log has why)".to_owned()),
        };
        self.worker = None;
        self.since = None;
        Some(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, y: i32, loc: &str) -> MapPlacement {
        MapPlacement {
            location: loc.into(),
            variation: "aa".into(),
            x,
            y,
            w: 1,
            h: 1,
            rotation: 0x10,
            flipped: false,
            climate: 0,
            any_variation: false,
            mask: None,
        }
    }

    #[test]
    fn only_the_chunks_that_differ() {
        let old = PlacedMap { width: 64, height: 64, placements: vec![p(1, 1, "a"), p(9, 1, "b"), p(17, 1, "c")], ..Default::default() };
        let new = PlacedMap {
            width: 64,
            height: 64,
            placements: vec![p(1, 1, "a"), p(9, 1, "x"), p(17, 1, "c"), p(30, 30, "d")],
            ..Default::default()
        };
        assert_eq!(changed_chunks(&old, &new), vec![(1, 0), (3, 3)]);

        // A 12 x 12 tile at (14, 2) reaches into the chunks to its right and below.
        let mut big = p(14, 2, "e");
        (big.w, big.h) = (12, 12);
        let new = PlacedMap { width: 64, height: 64, placements: vec![p(1, 1, "a"), big], ..Default::default() };
        assert_eq!(changed_chunks(&old, &new), vec![(1, 0), (1, 1), (2, 0), (2, 1), (3, 0), (3, 1)]);
    }
}

#[cfg(test)]
mod fill_cache_tests {
    use super::*;

    #[test]
    fn a_kept_fill_reads_back_with_its_messages() {
        let dir = std::env::temp_dir().join(format!("wce_fill_cache_test_{}", std::process::id()));
        let mut list = TileList { version: 11, battle_size: [4, 2], battle_centre: [2, 1], ..TileList::default() };
        list.origin_offset = [-2.0, -1.0];
        let messages = vec!["Failed to find tile for point 1, 2".to_owned(), "another".to_owned()];
        write_fill(&dir, 42, &list, &messages).expect("kept");
        let (back, said) = read_fill(&dir, 42).expect("read back");
        assert_eq!(back, list);
        assert_eq!(said, messages);
        assert!(read_fill(&dir, 43).is_none(), "another key");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
