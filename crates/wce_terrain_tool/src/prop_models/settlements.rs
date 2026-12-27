//! A campaign's settlements at its start in the view (`wce_terrain_io::attila::cities`): their buildings, aqueducts and sprawl near the
//! camera. Read on a thread, again beside those drawn when the start is made again; what is then as it was stays as it is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use wce_editor::editor::Editor;
use wce_foundation::id_hash::IdSet;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{FactionColours, LayerId, RenderScene};
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::cities::Cities;
use wce_terrain_io::attila::start::CampaignSource;

use super::{Ground, Seen, Stand, Standing, View, mesh};
use crate::squares::Squares;

/// After how many tiles more in memory the buildings still waiting for the ground under them are stood on it.
const LOADED_STEP: usize = 16;

/// How far up the walls stand (world units, `SprawlPiece::is_wall`).
const WALL_LIFT: f32 = 0.01;

/// What a piece stands on.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Ground,

    /// The ground, but the sea's level where that is under it: a port (capture A: Salona's at y 0, its cell 35 m under the sea).
    Sea,
    Wall,
}

/// A model of a settlement: a building, an aqueduct, a piece of the sprawl.
struct Piece {
    model: String,

    /// In the hex grid's world.
    at: (f64, f64),

    /// Clockwise seen from above.
    turn: f32,
    on: On,
    colours: Option<FactionColours>,
}

/// A campaign's settlements.
pub struct Settlements {
    pieces: Vec<Piece>,

    /// The hex grid's world, and its units a unit of the models (`Cities::model_scale`).
    world: (f64, f64),
    scale: f64,
}

/// The settlements' models, in their owners' `flags`.
fn pieces(c: &Cities, flags: &HashMap<String, FactionColours>) -> Vec<Piece> {
    let sixths = |turn: f32| turn * std::f32::consts::FRAC_PI_3;
    let colours = |region: &String| c.owners.get(region).and_then(|o| flags.get(o)).copied();
    // Turned as the sprawl is, by its sixths (a port's from its coast; the others 0 until their rule is known).
    let slots = c.slots.iter().filter_map(|s| {
        let on = if s.kind == "port" { On::Sea } else { On::Ground };
        Some(Piece { model: s.model.clone()?, at: s.world, turn: sixths(s.turn as f32), on, colours: colours(&s.region) })
    });
    // Those of the regions with an aqueduct building, by their rotation.
    let aqueducts =
        c.aqueducts.iter().map(|a| Piece { model: a.model.clone(), at: a.world, turn: a.rotation as f32, on: On::Ground, colours: None });
    // By their sixths (the hex's neighbours go clockwise from north, RPFM's `coords.rs`; ASSUMPTION: a piece's model has its first edge
    // north).
    let sprawl = c.sprawl.iter().filter_map(|s| {
        let on = if s.is_wall() { On::Wall } else { On::Ground };
        Some(Piece { model: s.model.clone()?, at: s.world, turn: sixths(s.turn as f32), on, colours: colours(&s.region) })
    });
    slots.chain(aqueducts).chain(sprawl).collect()
}

pub type SettlementsCell = Arc<OnceLock<Option<Arc<Settlements>>>>;

/// Starts the read of a map's settlements at its start, away from the UI.
pub fn read_settlements(e: &Editor, d: &MapDocument) -> SettlementsCell {
    let cell = Arc::new(std::sync::OnceLock::new());
    let (_, name) = crate::tool::map_kind(&d.name);
    let name = name.to_owned();
    let game = e.game();
    let (files, dir) = (e.files(), e.settings_ref().game_dir());
    let out = cell.clone();
    let made = d.start.made.clone();
    std::thread::spawn(move || {
        let cities = (|| {
            let source = CampaignSource::open(files?, game, dir).ok()?.with_start(made);
            let tables = wce_terrain_io::attila::cities::DisplayTables::read(&source);
            let map_data = source.map_file(&name, "map_data.esf").ok()?;
            let start = source.start(&name).ok()?;
            let cities = wce_terrain_io::attila::cities::read(&map_data, &start.startpos, &tables).ok()?;
            let thrones = game.key == wce_foundation::game::GameProfile::THRONES_OF_BRITANNIA.key;
            let flags = flag_colours(&source, thrones);
            Some(Arc::new(Settlements { pieces: pieces(&cities, &flags), world: cities.grid.world, scale: cities.model_scale }))
        })();
        let _ = out.set(cities);
    });
    cell
}

/// The factions' settlement colours (`Piece::colours`), from their `faction_banners` (sRGB, made linear). Attila: the owner's banner
/// primary in every channel, on every model of the settlement (`CAMPAIGN_SETTLEMENT_DISPLAY` takes `m_primary_banner_colour`,
/// `CAMPAIGN_BUILDING_RENDER_OBJECT::set_colour` gives it to the whole colour group). Thrones (`thrones`): its primary, secondary,
/// tertiary and black on the flags (`GpuMesh::flag`) alone, the rest white (capture V2: Gwined's FCFCFC / A91400 / 000000 / 0 on the
/// flags, the walls white).
fn flag_colours(source: &CampaignSource, thrones: bool) -> HashMap<String, FactionColours> {
    let linear = |hex: Option<&String>| -> [f32; 3] {
        let hex = hex.map_or("", |h| h.trim().trim_start_matches('#'));
        std::array::from_fn(|i| {
            let c = hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).map_or(0.0, |b| f32::from(b) / 255.0);
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
    };
    let mut out = HashMap::new();
    for r in source.rows("faction_banners_tables") {
        let Some(key) = r.get("key") else { continue };
        let primary = linear(r.get("primary_hex"));
        let colours = if thrones {
            FactionColours { colours: [primary, linear(r.get("secondary_hex")), linear(r.get("tertiary_hex")), [0.0; 3]], flags_only: true }
        } else {
            FactionColours { colours: [primary; 4], flags_only: false }
        };
        out.entry(key.clone()).or_insert(colours);
    }
    out
}

#[derive(Default)]
pub struct Cityscape {
    /// The settlements drawn, by their places (the map's cells).
    shown: Option<(Arc<Settlements>, Squares)>,

    /// Those being read; asked for: read at the next update.
    reading: Option<SettlementsCell>,
    asked: bool,
    pub standing: Standing,

    /// What they were last drawn for, and the ground: how many tiles it had.
    seen: Option<Seen>,
    ground: usize,
    ground_changed: Vec<[i32; 4]>,

    /// Those stood on ground whose tiles were not all in memory.
    unsure: IdSet<u64>,
}

impl Cityscape {
    pub fn new() -> Self {
        Self { asked: true, ..Default::default() }
    }

    /// Reads them again: beside those drawn, or (`forget`) in their place.
    pub fn ask(&mut self, forget: bool) {
        self.asked = true;
        if forget {
            (self.shown, self.reading, self.seen) = (None, None, None);
        }
    }

    /// Whether they are to be read now.
    pub fn take_asked(&mut self) -> bool {
        std::mem::take(&mut self.asked)
    }

    pub fn read(&mut self, cell: SettlementsCell) {
        self.reading = Some(cell);
    }

    pub fn reading(&self) -> Option<&SettlementsCell> {
        self.reading.as_ref()
    }

    /// The land or its tiles are others on these cells (x0, y0, x1, y1, end exclusive).
    pub fn ground_changed(&mut self, cells: [i32; 4]) {
        self.ground_changed.push(cells);
    }

    /// `ground`: the drawn ground at a frame point, and whether its tiles are in memory; `loaded`: how many the view has there.
    pub fn update(&mut self, v: &View, ground: Ground, loaded: usize, scene: &mut RenderScene, layer: LayerId) {
        wce_foundation::wce_prof!("props.settlements");
        let (w, h) = (f64::from(v.frame.map.width), f64::from(v.frame.map.height));
        if let Some(read) = self.reading.as_ref().and_then(|c| c.get()).cloned() {
            self.reading = None;
            self.seen = None;
            self.shown = read.map(|s| {
                let mut near = Squares::new(16.0);
                for (i, p) in s.pieces.iter().enumerate() {
                    near.put(i as u64, [p.at.0 / s.world.0 * w, (1.0 - p.at.1 / s.world.1) * h]);
                }
                (s, near)
            });
        }

        let seen = v.seen();
        let stood = loaded / LOADED_STEP;
        if self.seen.as_ref() == Some(&seen) && self.ground == stood && self.ground_changed.is_empty() {
            return;
        }
        // Moved on over the same ground: those that stay are as they are, but for the ones whose ground comes now.
        let same = self.seen.as_ref().is_some_and(|s| s.filters == seen.filters);
        let mut ids: Vec<u64> = if self.ground == stood { vec![] } else { self.unsure.iter().copied().collect() };
        (self.seen, self.ground) = (Some(seen), stood);
        let ground_changed = std::mem::take(&mut self.ground_changed);
        let Some((s, places)) = &self.shown else {
            let all: Vec<u64> = self.standing.keys().collect();
            return self.standing.follow(scene, layer, v.doc, all, |_| None);
        };

        let (cx, cy) = v.frame.cell_of(f64::from(v.target.x), f64::from(v.target.z));
        let (at, r) = ([cx, cy], v.filters.radius);
        ids.extend(self.standing.keys().filter(|&i| !same || !places.is_near(i, at, r)));
        ids.extend(places.near(at, r).into_iter().filter(|&i| !same || !self.standing.has(i)));

        for c in ground_changed {
            // Those in the rectangle, from the ones about it.
            let [x0, y0, x1, y1] = c.map(f64::from);
            let middle = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
            ids.extend(places.near(middle, (x1 - x0).hypot(y1 - y0) / 2.0 + 1.0).into_iter().filter(|&i| self.standing.has(i)));
        }

        let (a, b) = (v.frame.from_map.apply(0.0, 0.0), v.frame.from_map.apply(1.0, 0.0));
        // Frame units a model unit: the frame's per world unit times the models' world units a unit (their footprint decal, 0.405).
        let k = ((b.0 - a.0).hypot(b.1 - a.1) * w / s.world.0 * s.scale) as f32;
        let lift = WALL_LIFT / scene.game_units.max(1e-9);
        let unsure = RefCell::new(&mut self.unsure);
        self.standing.follow(scene, layer, v.doc, ids, |i| {
            unsure.borrow_mut().remove(&i);
            let p = s.pieces.get(i as usize).filter(|_| places.is_near(i, at, r))?;
            // None where the faction has not explored, each model at its own point, as the trees (RenderDoc, Rome 2's L1: a walled town, a
            // resource's grove and a port's piers under the clouds that the game draws nothing of; its instances there are the terrain's,
            // the lakes' and the rivers'). A settlement whose main slot is explored can have slots that are not.
            if v.filters.sight.as_deref().is_some_and(|s| !s.explored(p.at.0, p.at.1)) {
                return None;
            }
            let (fx, fz) = v.frame.from_map.apply(p.at.0 / s.world.0 * w, (1.0 - p.at.1 / s.world.1) * h);
            let (y, known) = ground(fx, fz);
            if !known {
                unsure.borrow_mut().insert(i);
            }
            let y = match p.on {
                On::Ground => y,
                On::Sea => y.max(v.frame.sea_y()),
                On::Wall => y + lift,
            };
            let (sin, cos) = p.turn.sin_cos();
            let mut world = Float4x4::IDENTITY;
            world.m[0] = [cos * k, 0.0, sin * k, fx as f32];
            world.m[1] = [0.0, k, 0.0, y];
            world.m[2] = [-sin * k, 0.0, cos * k, fz as f32];
            Some(Stand { world, payload: mesh(p.model.clone(), p.colours), item: u64::MAX, locked: false })
        });
    }

    pub fn clear(&mut self) {
        self.standing.clear();
        self.unsure.clear();
        self.seen = None;
    }
}
