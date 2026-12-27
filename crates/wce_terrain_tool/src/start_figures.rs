//! A campaign map's armies, navies and agents at its start, drawn as the game draws them (docs/plans/startpos_editing.md):
//! the characters the map shows (`wce_terrain_io::attila::characters`), each its art set's figure (`wce_render::campaign_character`)
//! idling at its world point, on the ground, turned by its facing. Read on a thread (the startpos and the models take seconds); the
//! figures near the camera are posed every frame, as the Tile tool's reference soldiers (`scene.update_pose`).
//!
//! Size: a model unit is a world unit (capture T2, TDD: the Isengard spy's figure 1.79 world units tall, its model 1.79; the instance
//! matrix's scale 1, turned by the facing, pi).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use wce_editor::editor::Editor;
use wce_foundation::math::{Float3, Float4x4, dot, length, rotation_y, translation};
use wce_render::campaign_character::{Afloat, CampaignCatalog, CampaignFigure, Wanted};
use wce_scene::render_scene::{DEFAULT_INSTANCE_PARAMS, DocumentId, EntityId, LayerId, MeshInstance, Payload, SourceRef};
use wce_terrain::campaign_characters::{CHARACTER_TABLES, FACTIONS};
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain_editor::document::MapDocument;
use wce_terrain_io::attila::characters::{self, Drawn, StartCharacter, StartCharacters, StartForce};
use wce_terrain_io::attila::cities::Cities;
use wce_terrain_io::attila::movement::Movement;
use wce_terrain_io::attila::places::Places;
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile_editor::tile_document::context::Frame;

/// A character drawn.
struct Placed {
    /// The character's id: the tables' when the start is edited as tables, else the startpos's.
    id: u32,

    /// Its world point (x east, y north) and facing (radians).
    world: (f64, f64),
    facing: f32,
    figure: Arc<CampaignFigure>,

    /// A navy, or an army at sea: afloat, on the sea's level.
    navy: bool,

    /// An army's banner's models (`CampaignCatalog::banner`, `standard`), each with how far over the banner's point it stands (world
    /// units: a standard's piece over its pole's foot; 0 for Attila's, which [`BANNER_RISE`] lifts), none for the others.
    banner: Vec<(String, f32)>,

    /// Rome 2's standard's cloth (`CampaignCatalog::cloth`), its strength's band (`BannerCloth::strength`) and its wind's phase.
    cloth: Option<(wce_render::campaign_character::StandardCloth, f32, f32)>,

    /// Its faction's key.
    faction: String,
}

/// How far up a standard's cloth its strength's band reaches a unit of its army (RenderDoc, Rome 2's capture A: 0.0675 and 0.225 for
/// armies of 3 and 10 units), at most a full army's 20.
const STRENGTH_PER_UNIT: f32 = 0.0225;
const STRENGTH_UNITS: usize = 20;

/// A standard's cloth over its pole's foot (world units): the crossbar's (capture A: both cloths' instances 0.537 over their feet).
const CLOTH_RISE: f32 = 0.538;

/// An army's banner, as the game places it (captures A and T0: four armies facing pi, Roman, Frankish, Gothmog's): its pieces at
/// one point, this far west and south of the army's (world units, not turned with it) and this far over its feet, at this scale
/// (the DLL's `ARMY_FLAG_SCALE`), unturned; each piece's instance there plus its pivot, as the renderer adds it.
const BANNER_OFFSET: (f64, f64) = (-0.40, -0.11);

/// An army's flag over its general's weapon bone (world units: the DLL's `ARMY_FLAG_Y_OFFSET`).
const ARMY_FLAG_Y_OFFSET: f32 = 0.2;
const BANNER_RISE: f32 = 0.80;
const BANNER_SCALE: f32 = 0.65;

/// Rome 2's standard (`MapFacts::campaign_standard_banner`, RenderDoc: captures A, C, F1, S, W, L1, six armies), unturned and unscaled:
/// on land at the same point as Attila's banner (A: 0.403 west and 0.128 south of its army), at sea on the army's own; its pole's foot
/// this far over the army's ground on land and over its transport at sea (rising and falling with it). Land: the pole's foot 0.463 and
/// 0.467 under the general's instance (A, W), which stands about 0.90 over its ground (A: its feet 30 pixels under the instance's point
/// through the capture's camera, on the ground the editor has there, 0.62); sea: the pole's instance 0.902 over the transport's (A, C,
/// F1, S, L1), the pole's pivot 1.039 over its foot.
const STANDARD_FOOT: (f32, f32) = (0.437, -0.137);

/// What the read gives: the figures, the world's size, and what could not be drawn.
struct Loaded {
    placed: Vec<Placed>,

    /// The armies at sea (their transports'), by world point.
    at_sea: Vec<(f64, f64)>,

    /// The banners are Rome 2's standards (`MapFacts::campaign_standard_banner`, [`STANDARD_FOOT`]), unscaled.
    standard: bool,

    /// The ships' scale (`MapFacts::campaign_ship_scale_milli`).
    ship_scale: f32,
    world: (f64, f64),
    notes: Vec<String>,
}

/// A drawn banner's model.
struct Banner {
    id: EntityId,
    model: String,
    colours: [[f32; 3]; 4],
}

/// The start's figures of the shown campaign map.
pub struct StartFigures {
    pub on: bool,

    /// How far from the camera's target figures are drawn (map cells).
    pub radius_cells: f64,

    /// The player's faction (the Terrain panel's pick, its lines' faction): the armies the campaign's script raises for it at the
    /// start are drawn too (Thrones' starting rebels).
    pub player: Option<String>,

    /// With the fog of war on, what the player sees (the lines' read): the game draws no character the player does not see (captures
    /// A, F1 of Rome 2: the armies under the clouds are not drawn); the player's own always (Rome 2's startpos gives the fog's read no
    /// line of sight of Rome's characters).
    pub sight: Option<Arc<wce_terrain_io::attila::shroud::CampaignShroud>>,

    /// What the figures are made from, by document; the ones drawn; and the read that replaces them, once done.
    base: Option<(DocumentId, Slot<Base>)>,
    loaded: Option<Arc<Loaded>>,
    read: Option<(Key, Slot<Loaded>)>,

    /// A figure shown at another world point than its own: one being dragged.
    pub moved: Option<(u32, (f64, f64))>,

    /// Where the figures drawn stand in the view, for picking; the view's units a world unit.
    standing: Vec<(u32, Float3)>,
    unit: f32,
    layer: LayerId,
    entities: Vec<EntityId>,

    /// The banners' pieces drawn, by character and piece.
    banners: HashMap<(u32, usize), Banner>,

    /// Figures drawn, and the start's figures in all.
    pub count: usize,
    pub total: usize,
}

impl Default for StartFigures {
    fn default() -> Self {
        Self {
            on: true,
            radius_cells: 160.0,
            player: None,
            sight: None,
            base: None,
            loaded: None,
            read: None,
            moved: None,
            standing: vec![],
            unit: 0.0,
            layer: 0,
            entities: vec![],
            banners: Default::default(),
            count: 0,
            total: 0,
        }
    }
}

/// What the figures of a map's start are made from, read once: the campaign's files, its tables' catalogue and the settlements.
struct Base {
    source: CampaignSource,
    campaign: String,
    catalog: Arc<CampaignCatalog>,
    cities: Cities,
    cultures: Arc<HashMap<String, String>>,

    /// The start of the startpos, and what it drew for the characters of the tables it was made of.
    start: StartCharacters,
    drawn: Arc<HashMap<String, Drawn>>,
    places: Option<Arc<Places>>,

    /// The figures made, by what they were wanted as: an edit makes only the ones it changes.
    figures: Arc<Mutex<HashMap<String, Result<Arc<CampaignFigure>, String>>>>,
}

/// What a read is for.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    doc: DocumentId,

    /// The season is winter (the art sets' `winter` rows).
    winter: bool,
    player: Option<String>,

    /// The state of the tables the characters are read from.
    revision: u64,
}

type Slot<T> = Arc<OnceLock<Option<Arc<T>>>>;

impl Base {
    fn read(source: CampaignSource, name: &str, tables: Option<&CampaignTables>, movement: Option<Arc<Movement>>) -> Option<Self> {
        let start = source.start(name).ok()?;
        let mut chars = characters::read(&start.startpos).ok()?;
        // The map's own slot cells too: a settlement whose startpos leaves its cells unset still keeps its characters in.
        let map_data = source.map_file(name, "map_data.esf").ok()?;
        let cities = wce_terrain_io::attila::cities::read(&map_data, &start.startpos, &Default::default()).ok()?;
        chars.settlement_cells.extend(cities.slots.iter().map(|s| (u32::from(s.cell.0), u32::from(s.cell.1))));
        let catalog = CampaignCatalog::load(source.files.as_ref(), &source.schema);
        let cultures = source
            .rows("cultures_subcultures_tables")
            .iter()
            .filter_map(|r| Some((r.get("subculture")?.clone(), r.get("culture")?.clone())))
            .collect();
        let places = movement.map(|m| Arc::new(Places::new(m, &cities)));
        let drawn = tables.zip(places.as_ref()).map(|(t, p)| characters::drawn(t, &chars, p)).unwrap_or_default();
        Some(Self {
            campaign: start.campaign,
            source,
            catalog: Arc::new(catalog),
            cities,
            cultures: Arc::new(cultures),
            start: chars,
            drawn: Arc::new(drawn),
            places,
            figures: Arc::default(),
        })
    }

    /// The same on a changed map: its settlements and hexes; the figures made are kept.
    fn on_map(&self, cities: Cities, movement: Arc<Movement>) -> Self {
        let mut start = self.start.clone();
        start.settlement_cells = cities.slots.iter().map(|s| (u32::from(s.cell.0), u32::from(s.cell.1))).collect();
        Self {
            source: self.source.clone(),
            campaign: self.campaign.clone(),
            catalog: self.catalog.clone(),
            cultures: self.cultures.clone(),
            places: Some(Arc::new(Places::new(movement, &cities))),
            cities,
            start,
            drawn: self.drawn.clone(),
            figures: self.figures.clone(),
        }
    }

    /// The characters shown: the tables' when the start is edited as tables, else the startpos's; and the rebel armies the campaign's
    /// scripts raise at the start for the player (Thrones' `vik_starting_rebellions.lua`), as armies of the culture's rebels
    /// (`<...>rebels_<culture>`, ASSUMPTION: capture V2's figure wears `vik_fact_rebels_welsh`'s colours) at the script's hex, facing as
    /// the start's armies, with no legacy emblem (the default decorator).
    fn characters(&self, tables: Option<&CampaignTables>, player: Option<&String>) -> StartCharacters {
        let mut chars = match tables.zip(self.places.as_ref()) {
            Some((t, places)) => {
                let cultures = |faction: &str| {
                    let sub = self.catalog.subculture(faction).to_owned();
                    (self.cultures.get(&sub).cloned().unwrap_or_default(), sub)
                };
                let settlement_cells = self.start.settlement_cells.clone();
                StartCharacters { settlement_cells, ..characters::of_tables(t, places, &self.drawn, &cultures) }
            }
            None => self.start.clone(),
        };

        let Some(player) = player else { return chars };
        let files = &self.source.files;
        let rebels = files
            .list(&format!("campaigns/{}/", self.campaign), ".lua")
            .into_iter()
            .filter_map(|p| files.read(&p).ok())
            .flat_map(|b| characters::scripted_rebels(&String::from_utf8_lossy(&b)))
            .filter(|r| &r.player == player);
        for (k, r) in rebels.enumerate() {
            let suffix = format!("rebels_{}", r.culture);
            let Some(faction) = self.catalog.faction_keys().find(|f| f.ends_with(&suffix)).map(str::to_owned) else { continue };
            let id = u32::MAX - k as u32;
            chars.forces.insert(
                id,
                StartForce {
                    id,
                    faction: faction.clone(),
                    commander: id,
                    navy: false,
                    residence: None,
                    units: vec![],
                    emblem: String::new(),
                },
            );
            chars.characters.push(StartCharacter {
                id,
                subculture: self.catalog.subculture(&faction).to_owned(),
                faction,
                kind: "general".to_owned(),
                art_set: String::new(),
                culture: String::new(),
                world: self.cities.grid.centre(r.cell),
                cell: r.cell,
                facing: std::f32::consts::PI,
                force: Some(id),
                leader: false,
            });
        }
        chars
    }

    fn figure(&self, wanted: &Wanted) -> Result<Arc<CampaignFigure>, String> {
        let key = format!("{wanted:?}");
        let made = |m: &Mutex<HashMap<String, _>>| m.lock().ok().and_then(|f| f.get(&key).cloned());
        made(&self.figures).unwrap_or_else(|| {
            let figure = self.catalog.figure(&|p: &str| self.source.files.read(p).ok(), wanted).map(Arc::new);
            if let Ok(mut f) = self.figures.lock() {
                f.insert(key, figure.clone());
            }
            figure
        })
    }

    /// The figures of the characters shown. A land army standing on water (the LF under the sea there) is at sea: its `sea_uniform` (a
    /// transport ship), as the game's.
    fn load(&self, chars: &StartCharacters, frame: &Frame, winter: bool, game: &wce_vfs::GameProfile) -> Loaded {
        let (standard, ship_scale) = (game.map.campaign_standard_banner, game.map.campaign_ship_scale_milli as f32 / 1000.0);
        let world = self.cities.grid.world;
        let mut notes: Vec<String> = vec![];
        let mut at_sea = vec![];
        let (w, h) = (f64::from(frame.map.width), f64::from(frame.map.height));
        let on_water = |at: (f64, f64)| {
            let (fx, fz) = frame.from_map.apply(at.0 / world.0 * w, (1.0 - at.1 / world.1) * h);
            frame.lift(fx, fz) < frame.sea_y()
        };
        let (catalog, exists) = (&self.catalog, |p: &str| self.source.files.exists(p));
        let placed = chars
            .on_map()
            .filter_map(|c| {
                let force = chars.force_of(c);
                let afloat = match force {
                    Some(f) if f.navy => Afloat::Navy,
                    Some(_) if on_water(c.world) => Afloat::Sea,
                    _ => Afloat::Land,
                };
                if afloat == Afloat::Sea {
                    at_sea.push(c.world);
                }
                let art_set = if c.art_set.is_empty() {
                    catalog.art_set_for(&c.kind, &c.faction, &c.subculture, &c.culture).unwrap_or_default().to_owned()
                } else {
                    c.art_set.clone()
                };
                let wanted = Wanted { art_set, afloat, leader: c.leader, winter, faction: c.faction.clone(), seed: u64::from(c.id) };
                // A land army carries its banner, on Rome 2 at sea too (capture A: its transport carries the standard); agents and
                // fleets none.
                let banner = match force {
                    Some(f) if standard && afloat != Afloat::Navy => catalog.standard(&c.faction, &f.emblem, &exists),
                    Some(f) if afloat == Afloat::Land => {
                        catalog.banner(&c.faction, &f.emblem, &exists).into_iter().map(|m| (m, 0.0)).collect()
                    }
                    _ => vec![],
                };
                let cloth = force.filter(|_| standard && !banner.is_empty()).and_then(|f| {
                    let cloth = catalog.cloth(&c.faction, &exists)?;
                    let strength = f.units.len().min(STRENGTH_UNITS) as f32 * STRENGTH_PER_UNIT;
                    // Each army its own phase (the game's look random: 0.68 and 0.08 in capture A).
                    let wind = (u64::from(c.id).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32;
                    Some((cloth, strength, wind))
                });
                match self.figure(&wanted) {
                    Ok(figure) => Some(Placed {
                        id: c.id,
                        world: c.world,
                        facing: c.facing,
                        figure,
                        navy: afloat != Afloat::Land,
                        banner,
                        cloth,
                        faction: c.faction.clone(),
                    }),
                    Err(err) => {
                        notes.push(format!("{} {} ({}): {err}", c.kind, c.id, c.faction));
                        None
                    }
                }
            })
            .collect();
        Loaded { placed, at_sea, standard, ship_scale, world, notes }
    }
}

/// Starts the read of the figures `key` is for on a worker; `base` is read first when nothing has.
fn load(e: &Editor, key: &Key, name: String, frame: Arc<Frame>, base: Slot<Base>) -> Slot<Loaded> {
    let cell: Slot<Loaded> = Arc::default();
    let out = cell.clone();
    let game = e.game();
    let (files, dir) = (e.files(), e.settings_ref().game_dir());
    let doc = e.docs.find_as::<MapDocument>(key.doc);
    let made = doc.and_then(|d| d.start.made.clone());
    let tables = doc.and_then(|d| d.start_tables().cloned());
    let movement = doc.and_then(|d| d.movement.clone());
    let (winter, player) = (key.winter, key.player.clone());
    std::thread::spawn(move || {
        let base = base.get_or_init(|| {
            let source = CampaignSource::open(files?, game, dir).ok()?.with_start(made);
            Base::read(source, &name, tables.as_ref(), movement).map(Arc::new)
        });
        let loaded = base.as_ref().map(|b| Arc::new(b.load(&b.characters(tables.as_ref(), player.as_ref()), &frame, winter, game)));
        if let Some(l) = &loaded {
            wce_foundation::log::info(format!(
                "terrain {name}: the start's figures: {} drawn ({} armies at sea: {:?}){}",
                l.placed.len(),
                l.at_sea.len(),
                l.at_sea.iter().take(4).collect::<Vec<_>>(),
                if l.notes.is_empty() { String::new() } else { format!(", {} not: {}", l.notes.len(), l.notes.join("; ")) }
            ));
        } else {
            wce_foundation::log::info(format!("terrain {name}: the start's characters not read"));
        }
        let _ = out.set(loaded);
    });
    cell
}

impl StartFigures {
    /// The start changed: read again at the next update.
    pub fn forget_start(&mut self) {
        (self.base, self.read, self.loaded) = (None, None, None);
    }

    /// The map's settlements or hexes changed: the characters are placed again on it, those drawn before staying until they are.
    pub fn follow_map(&mut self, doc: DocumentId, cities: Cities, movement: Arc<Movement>) {
        let Some((_, base)) = self.base.as_ref().filter(|(of, _)| *of == doc) else { return };
        let Some(read) = base.get().cloned().flatten() else { return self.forget_start() };
        self.base = Some((doc, Arc::new(OnceLock::from(Some(Arc::new(read.on_map(cities, movement)))))));
        self.read = None;
    }

    /// Where armies, navies and agents may start on the map shown, once read.
    pub fn places(&self) -> Option<Arc<Places>> {
        self.base.as_ref()?.1.get()?.as_ref()?.places.clone()
    }

    /// Where a character's figure stands in the view.
    pub fn at(&self, id: u32) -> Option<Float3> {
        self.standing.iter().find(|s| s.0 == id).map(|s| s.1)
    }

    /// The character whose figure a ray of the camera (origin, direction) passes the nearest to, at its body.
    pub fn pick(&self, (o, d): (Float3, Float3)) -> Option<u32> {
        // A figure is about 1.8 world units tall (the module's notes).
        const MIDDLE: f32 = 0.9;
        const REACH: f32 = 1.0;
        let along = |p: Float3| dot(p - o, d);
        self.standing
            .iter()
            .map(|&(id, at)| (id, at + Float3::new(0.0, MIDDLE * self.unit, 0.0)))
            .filter(|&(_, p)| along(p) > 0.0)
            .map(|(id, p)| (id, length(p - (o + d * along(p)))))
            .filter(|&(_, off)| off < REACH * self.unit)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Waits up to `max` for the read (scripts: `terrain_settle`). False: still reading.
    pub fn wait(&self, max: std::time::Duration) -> bool {
        let Some((_, cell)) = &self.read else { return true };
        let t0 = std::time::Instant::now();
        while cell.get().is_none() {
            if t0.elapsed() >= max {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// The figures near the camera, posed for the editor's clock (`ground`: the drawn ground at a frame point).
    /// `winter`: the view's season is winter.
    pub fn update(&mut self, e: &mut Editor, doc: DocumentId, frame: Option<Arc<Frame>>, ground: &dyn Fn(f64, f64) -> f32, winter: bool) {
        let Some(frame) = frame.filter(|_| self.on && e.scene.campaign) else { return self.clear(e) };
        let Some(d) = e.docs.find_as::<MapDocument>(doc) else { return self.clear(e) };
        let (kind, name) = crate::tool::map_kind(&d.name);
        if kind != wce_terrain::MapKind::Campaign {
            return self.clear(e);
        }
        let revision = d.start_revision_of(&CHARACTER_TABLES).max(d.start_revision_of(&[FACTIONS]));
        let name = name.to_owned();
        let key = Key { doc, winter, player: self.player.clone(), revision };
        if self.base.as_ref().is_none_or(|(of, _)| *of != doc) {
            self.clear(e);
            (self.base, self.loaded, self.read) = (Some((doc, Arc::default())), None, None);
        }
        // One read at a time; the figures before stay until it is done.
        let done = self.read.as_ref().is_none_or(|(_, c)| c.get().is_some());
        if done
            && self.read.as_ref().is_none_or(|(k, _)| *k != key)
            && let Some(base) = self.base.as_ref().map(|(_, b)| b.clone())
        {
            let cell = load(e, &key, name, frame.clone(), base);
            self.read = Some((key, cell));
        }
        if let Some(l) = self.read.as_ref().and_then(|(_, c)| c.get().cloned())
            && self.loaded.as_ref().map(Arc::as_ptr) != l.as_ref().map(Arc::as_ptr)
        {
            // What is drawn of those that are as they were stays.
            if l.is_none() {
                self.clear(e);
            }
            (self.loaded, self.moved) = (l, None);
        }
        let Some(loaded) = self.loaded.clone() else { return };
        self.total = loaded.placed.len();

        let (w, h) = (f64::from(frame.map.width), f64::from(frame.map.height));
        let (a, b) = (frame.from_map.apply(0.0, 0.0), frame.from_map.apply(1.0, 0.0));
        // Frame units a world unit (a model unit: capture T2).
        let k = ((b.0 - a.0).hypot(b.1 - a.1) * w / loaded.world.0) as f32;
        let cam = e.viewport.camera();
        let (cx, cy) = frame.cell_of(f64::from(cam.target.x), f64::from(cam.target.z));
        let time = e.clock.time() as f32;
        let mut placed: Vec<(Float4x4, wce_scene::render_scene::SkinnedInstance)> = vec![];
        let mut banners: Vec<((u32, usize), Float4x4, &str, [[f32; 3]; 4])> = vec![];
        let mut cloths: Vec<wce_scene::render_scene::BannerCloth> = vec![];
        let mut count = 0;
        let to_frame = |wx: f64, wy: f64| frame.from_map.apply(wx / loaded.world.0 * w, (1.0 - wy / loaded.world.1) * h);
        self.unit = k;
        self.standing.clear();
        for p in &loaded.placed {
            let at = self.moved.filter(|(id, _)| *id == p.id).map_or(p.world, |(_, at)| at);
            let (x, y) = (at.0 / loaded.world.0 * w, (1.0 - at.1 / loaded.world.1) * h);
            let unseen = self.sight.as_ref().is_some_and(|s| !s.sees(at.0, at.1)) && self.player.as_deref().is_none_or(|f| f != p.faction);
            if (x - cx).hypot(y - cy) > self.radius_cells || unseen {
                continue;
            }
            let (fx, fz) = frame.from_map.apply(x, y);
            let y = if p.navy { ground(fx, fz).max(frame.sea_y()) } else { ground(fx, fz) };
            self.standing.push((p.id, Float3::new(fx as f32, y, fz as f32)));
            let place = translation(Float3::new(fx as f32, y, fz as f32)) * rotation_y(p.facing);
            if !p.banner.is_empty() {
                let (offset, rise, scale) = match (loaded.standard, p.navy) {
                    (false, _) => (BANNER_OFFSET, BANNER_RISE, BANNER_SCALE),
                    (true, false) => (BANNER_OFFSET, STANDARD_FOOT.0, 1.0),
                    (true, true) => ((0.0, 0.0), STANDARD_FOOT.1, 1.0),
                };
                // Attila's army on land: its flag at the general's weapon bone as posed now, `ARMY_FLAG_Y_OFFSET` over it
                // (`CHARACTER_RENDER_DETAILS::render_character`, `draw`); the capture's offset where the figure has no such bone.
                let bone = (!loaded.standard && !p.navy)
                    .then(|| p.figure.flag_point(time))
                    .flatten()
                    .map(|b| (place * wce_foundation::math::scaling(k)).transform_point(b));
                let ((bx, bz), base) = match bone {
                    Some(b) => ((f64::from(b.x), f64::from(b.z)), b.y + ARMY_FLAG_Y_OFFSET * k),
                    None => (to_frame(at.0 + offset.0, at.1 + offset.1), y + rise * k),
                };
                for (j, (model, own)) in p.banner.iter().enumerate() {
                    let mut world = translation(Float3::new(bx as f32, base + own * k, bz as f32));
                    for row in 0..3 {
                        world.m[row][row] = k * scale;
                    }
                    // The army's faction's colours (V2: Gwined's standard takes its uniform colours and its banner's primary).
                    banners.push(((p.id, j), world, model.as_str(), p.figure.colours));
                }
                if let Some((cloth, strength, wind)) = &p.cloth {
                    let mut world = translation(Float3::new(bx as f32, base + CLOTH_RISE * k, bz as f32));
                    for row in 0..3 {
                        world.m[row][row] = k * scale;
                    }
                    let (a, b) = (cloth.primary, cloth.secondary);
                    cloths.push(wce_scene::render_scene::BannerCloth {
                        world,
                        model: cloth.model.clone(),
                        layers: cloth.layers.clone(),
                        normal: cloth.normal.clone(),
                        colours: [a, [1.0; 3], b, [1.0; 3], b, b],
                        strength: *strength,
                        wind_offset: *wind,
                    });
                }
            }
            for figure in p.figure.instances(time, true) {
                let mut world = place;
                let s = k * figure.scale * if p.navy { loaded.ship_scale } else { 1.0 };
                for row in 0..3 {
                    for column in 0..3 {
                        world.m[row][column] *= s;
                    }
                }
                placed.push((world * figure.local, figure.instance));
            }
            count += 1;
        }
        self.count = count;
        if e.scene.banner_cloths != cloths {
            e.scene.banner_cloths = cloths;
        }

        if self.layer == 0 || e.scene.layer(self.layer).is_none() {
            self.layer = e.scene.add_layer(doc, "start figures");
            self.entities.clear();
            self.banners.clear();
        }
        // As many as there are poses: an entity takes whichever comes to it, each frame.
        self.entities.retain(|&id| e.scene.find(id).is_some());
        if self.entities.len() != placed.len() {
            let gone = self.entities.split_off(placed.len().min(self.entities.len()));
            e.scene.remove_ids(&gone);
            let more = (self.entities.len()..placed.len())
                .map(|_| {
                    let id = e.scene.add(
                        self.layer,
                        Float4x4::IDENTITY,
                        Payload::CameraRig(Default::default()),
                        SourceRef { doc, item: u64::MAX },
                    );
                    // Read only: nothing of the document's to select.
                    if let Some(en) = e.scene.find_mut(id) {
                        en.locked = true;
                    }
                    id
                })
                .collect::<Vec<_>>();
            self.entities.extend(more);
        }
        for (&entity, (world, instance)) in self.entities.iter().zip(placed) {
            e.scene.update_pose(entity, world, instance);
        }

        // The banners: added as they come near, moved with the ground under them (it rises as tiles load), gone as they leave.
        let keep: HashMap<(u32, usize), (&str, [[f32; 3]; 4])> = banners.iter().map(|b| (b.0, (b.2, b.3))).collect();
        let stays = |k: &(u32, usize), b: &Banner| keep.get(k).is_some_and(|k| *k == (b.model.as_str(), b.colours));
        let gone: Vec<EntityId> = self.banners.extract_if(|k, b| !stays(k, b)).map(|(_, b)| b.id).collect();
        e.scene.remove_ids(&gone);
        for (key, world, model, colours) in banners {
            match self.banners.get(&key) {
                Some(&Banner { id, .. }) => {
                    if e.scene.find(id).is_some_and(|en| en.world != world) {
                        e.scene.update_world_quiet(id, world);
                    }
                }
                None => {
                    let p16 = DEFAULT_INSTANCE_PARAMS;
                    let mesh = MeshInstance {
                        model: model.to_owned(),
                        casts_shadow: true,
                        lod: true,
                        p4: [p16[0], p16[1], p16[2], p16[3]],
                        p5: [p16[4], p16[5], p16[6], p16[7]],
                        p6: [p16[8], p16[9], p16[10], p16[11]],
                        p7: [p16[12], p16[13], p16[14], p16[15]],
                        burning: false,
                        faction_colours: Some(wce_scene::render_scene::FactionColours { colours, flags_only: false }),
                        cloth: None,
                    };
                    let id = e.scene.add(self.layer, world, Payload::MeshInstance(mesh), SourceRef { doc, item: u64::MAX });
                    if let Some(en) = e.scene.find_mut(id) {
                        en.locked = true;
                    }
                    self.banners.insert(key, Banner { id, model: model.to_owned(), colours });
                }
            }
        }
    }

    pub fn clear(&mut self, e: &mut Editor) {
        if self.layer != 0 {
            e.scene.remove_layer(self.layer);
        }
        (self.layer, self.count) = (0, 0);
        self.standing.clear();
        self.entities.clear();
        self.banners.clear();
        e.scene.banner_cloths.clear();
    }
}
