//! Opening a map: the maps there are, what each is read from, its reading on a worker and its document taken in.

use super::*;

/// A map read on a worker: what its document is made of (the document itself stays on the UI thread).
pub(super) struct Loaded {
    pub(super) name: String,
    pub(super) source: MapSource,
    pub(super) model: Option<wce_terrain::MapModel>,
    pub(super) placed: Arc<wce_tile::battle_map::context::PlacedMap>,
    pub(super) locations: Option<wce_tile::battle_map::locations::BattleLocations>,
    pub(super) db: Arc<TileDatabase>,

    /// BOB's messages of the fill (a kit map).
    pub(super) messages: Vec<String>,
    pub(super) fill: Option<wce_terrain_editor::document::KitFill>,

    /// `MapDocument::game_placements`.
    pub(super) game_placements: bool,

    /// A campaign's roads at its start (none for a battle map, or when its files can't be read).
    pub(super) roads: Option<Arc<wce_terrain_io::attila::roads::CampaignRoads>>,
    pub(super) movement: Option<Arc<wce_terrain_io::attila::movement::Movement>>,

    /// A campaign's start as the project's tables, or why they can't be read.
    pub(super) start: Result<Option<StartRead>, String>,

    /// A campaign map's trees, or why they can't be read.
    pub(super) forest: Result<Option<wce_terrain_editor::forest::ForestRead>, String>,

    /// `MapDocument::from_project`.
    pub(super) from_project: bool,

    /// Read from an autosave copy (`OpenInputs::restored_from`).
    pub(super) restored_from: Option<PathBuf>,

    /// A campaign's world bounds (`campaign_maps/<map>/map_data.esf`), the frame of its `.terry` and markers.
    pub(super) world: Option<[f64; 4]>,
}

impl Loaded {
    pub(super) fn document(self) -> Box<MapDocument> {
        let mut d = MapDocument::new(self.name, self.source, self.model, self.placed, self.locations, self.db);
        d.fill_messages = self.messages;
        d.kit_fill = self.fill;
        d.game_placements = self.game_placements;
        d.view_roads = self.roads;
        d.movement = self.movement;
        d.restored_from = self.restored_from;
        d.from_project = self.from_project;
        match self.start.and_then(|s| s.map(|s| s.give(&mut d)).transpose()) {
            Ok(Some(said)) => log::info(format!("terrain open {}: {said}", d.name)),
            Ok(None) => {}
            Err(err) => log::error(format!("terrain open {}: the campaign's start: {err}", d.name)),
        }
        d.terry_frame = if map_kind(&d.name).0 == MapKind::Campaign {
            wce_terrain_editor::document::TerryFrame::campaign(d.placed.width, d.placed.height, self.world)
        } else {
            wce_terrain_editor::document::TerryFrame::BATTLE
        };
        match self.forest {
            Ok(Some(f)) => {
                match &f.image {
                    Ok(Some(i)) => log::info(format!("terrain open {}: {}", d.name, i.said)),
                    Ok(None) => {}
                    Err(err) => log::error(format!("terrain open {}: the map's trees have no layer: {err}", d.name)),
                }
                d.take_forest(f);
            }
            Ok(None) => {}
            Err(err) => log::error(format!("terrain open {}: the trees: {err}", d.name)),
        }
        Box::new(d)
    }
}

#[allow(clippy::large_enum_variant)]
// Sent once per map opened, moved not copied: boxing the large variant would buy nothing.
pub(super) enum Job {
    Opened(Result<Loaded, String>),
    Built(DocumentId, Box<Streamer>),
    Start(DocumentId, Result<Option<Box<StartRead>>, String>),
}

/// A kit campaign map's prefix in the map list (`campaigns/main_attila_map`).
pub(crate) const CAMPAIGN: &str = "campaigns/";

/// A map name's kind and folder name (`campaigns/<name>`: a kit campaign map).
pub(crate) fn map_kind(name: &str) -> (MapKind, &str) {
    // A campaign map of the packs (`campaigns/<map> (game files)`) is named by its folder too.
    match name.strip_prefix(CAMPAIGN) {
        Some(n) => (MapKind::Campaign, n.strip_suffix(wce_map_view::maps::GAME_FILES).unwrap_or(n)),
        None => (MapKind::Battle, name),
    }
}

/// The folder of a kit map under a `raw_data` (`terrain/battles/<map>`, `terrain/campaigns/<map>`).
pub(crate) fn kit_map_dir(raw: &std::path::Path, name: &str) -> PathBuf {
    match map_kind(name) {
        (MapKind::Campaign, n) => raw.join("terrain/campaigns").join(n),
        (_, n) => raw.join("terrain/battles").join(n),
    }
}

/// A built map's heights: a folder with them is a saved copy of one.
pub(super) const BUILT_LF: &str = "lf_height_map.dds";

/// How a map is opened that the projects have too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HowOpened {
    /// As the place asked for has it; a battle map of the packs is made into a project again.
    Fresh,

    /// A battle map of the packs only to be looked at: nothing is written.
    Look,
}

/// The tile database folder of a kind of map.
pub(super) fn database_dir(kind: MapKind) -> &'static str {
    if kind == MapKind::Campaign { "terrain/tiles/campaign/_tile_database" } else { "terrain/tiles/battle/_tile_database" }
}

/// A tile database's `RENDER_PARAMS` `lf_height` and `vertical_offset` (its `_settings.xml`).
pub(super) fn render_lf(settings: &std::path::Path) -> Option<(f64, f64)> {
    let doc = wce_formats::xml_doc::XmlDoc::parse(std::fs::read(settings).ok()?).ok()?;
    let e = doc.elements().iter().position(|el| el.name == "RENDER_PARAMS")?;
    Some((doc.get(e, "lf_height")?.trim().parse().ok()?, doc.get(e, "vertical_offset")?.trim().parse().ok()?))
}

/// Campaign metadata follows the layered database's first settings file, independently of the map resources' source.
pub(super) fn campaign_render_lf(roots: &[PathBuf], kind: MapKind) -> Option<(f64, f64)> {
    if kind != MapKind::Campaign {
        return None;
    }
    let settings = roots.iter().map(|r| r.join(database_dir(kind)).join("_settings.xml")).find(|p| p.is_file())?;
    render_lf(&settings)
}

#[cfg(test)]
mod campaign_metadata_tests {
    use super::*;

    #[test]
    fn settings_follow_database_order_independently_of_map_resources() {
        let scratch = std::env::temp_dir().join(format!(
            "wce-campaign-metadata-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let roots: Vec<_> = ["project", "kit-first", "kit-second"].iter().map(|s| scratch.join(s)).collect();
        let settings: Vec<_> = roots.iter().map(|r| r.join(database_dir(MapKind::Campaign)).join("_settings.xml")).collect();
        for p in &settings {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        }
        let write = |i: usize, height: f64, offset: f64| {
            let xml = format!(r#"<ROOT><RENDER_PARAMS lf_height="{height}" vertical_offset="{offset}"/></ROOT>"#);
            std::fs::write(&settings[i], xml).unwrap()
        };
        write(1, 810., 42.);
        write(2, 920., 16.);
        // A saved map and even an incomplete project database directory must not hide the kit's metadata.
        std::fs::create_dir_all(kit_map_dir(&roots[0], "campaigns/test")).unwrap();
        assert_eq!(campaign_render_lf(&roots, MapKind::Campaign), Some((810., 42.)));
        // The project's complete settings file is authoritative over both kits.
        write(0, 1234., 56.);
        assert_eq!(campaign_render_lf(&roots, MapKind::Campaign), Some((1234., 56.)));
        // As with TileDatabase::load_layered, a first settings file lacking a value does not borrow it from a later file.
        std::fs::write(&settings[0], b"<ROOT/>").unwrap();
        assert_eq!(campaign_render_lf(&roots, MapKind::Campaign), None);
        // The native-map adapter's single packs database and battle-map defaults keep their existing behavior.
        assert_eq!(campaign_render_lf(&roots[1..2], MapKind::Campaign), Some((810., 42.)));
        assert_eq!(campaign_render_lf(&roots, MapKind::Battle), None);
        for p in settings {
            if p.is_file() {
                std::fs::remove_file(p).unwrap();
            }
        }
    }
}

#[cfg(test)]
#[path = "../campaign_metadata_native_tests.rs"]
mod campaign_metadata_native_tests;

/// An Assembly Kit as the map list names it: the folder holding it (`Total War Attila` for `<game>/assembly_kit/raw_data`), else its own.
pub(super) fn kit_name(raw: &std::path::Path) -> String {
    let kit = raw.parent().unwrap_or(raw);
    let named =
        if kit.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("assembly_kit")) { kit.parent() } else { Some(kit) };
    named.and_then(|p| p.file_name()).map_or_else(|| raw.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A kit's campaign maps (folders with a `tile_map.png`), as the map list names them.
pub(super) fn kit_campaign_maps(raw: &std::path::Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(raw.join("terrain/campaigns"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("tile_map.png").is_file())
        .map(|e| format!("{CAMPAIGN}{}", e.file_name().to_string_lossy()))
        .collect();
    out.sort();
    out
}

/// The packs' tile map of a kit battle map (`main_attila_map`; the settlement maps are in no pack).
fn game_tile_map(i: &OpenInputs) -> Option<wce_tile::battle_map::tile_map::TileMap> {
    let (MapKind::Battle, name) = map_kind(&i.name) else { return None };
    let read = |file: &str| i.files.as_ref()?.read(&format!("terrain/battles/{name}/{file}")).ok();
    wce_tile::battle_map::tile_map::TileMap::parse(&read("tile_map.index")?, &read("tile_map.tiles")?)
        .map_err(|e| log::warn(format!("terrain open {name}: the packs' tile map: {e}")))
        .ok()
}

/// What opening a map needs, taken from the editor on the UI thread.
pub(super) struct OpenInputs {
    pub(super) name: String,
    pub(super) game_dir: &'static str,
    pub(super) raw: PathBuf,

    /// The `raw_data` folders kit-layout files are looked for in (`kit_roots`: the projects', then the kits'; the packs' tree in Rome 2).
    pub(super) roots: Vec<PathBuf>,
    pub(super) db: Arc<TileDatabase>,
    pub(super) render_lf: Option<(f64, f64)>,
    pub(super) files: Option<Arc<dyn Files>>,
    pub(super) packs: Option<Arc<PacksTree>>,

    /// A game without kit maps (Rome 2): the pack map is edited in its built form, from this folder when it has a saved copy (the
    /// projects' `working_data/terrain/battles/<map>`), else from the packs.
    pub(super) built: Option<PathBuf>,

    /// The built map as the packs have it, whatever the projects saved of it.
    pub(super) as_shipped: bool,

    /// A battle map of the packs made into a project before it is read.
    pub(super) extract: Option<extract::Extract>,

    /// The game and its install folder (a campaign's startpos and db: its roads at the start).
    pub(super) game: &'static wce_foundation::game::GameProfile,
    pub(super) install: Option<PathBuf>,
    pub(super) start: StartPlaces,

    /// The map is read from an autosave copy (this folder, `raw` or `built` pointing into it): the document is modified until saved.
    pub(super) restored_from: Option<PathBuf>,
}

/// The `raw_data` folders a placement's tile and a kit map are looked for in, in order: the projects' kit layout, then the Assembly Kits in
/// the settings' order (`wce_tile::sources`).
pub(crate) fn kit_roots(e: &Editor) -> Vec<PathBuf> {
    let mut roots = e.settings_ref().assembly_kit_raw_dirs();
    roots.retain(|raw| raw.join("terrain").is_dir());
    let projects = e.settings_ref().kit_projects_dir().join("raw_data");
    if projects.join("terrain").is_dir() {
        roots.insert(0, projects);
    }

    roots
}

/// Where a kit map saves: its folder in the projects' kit layout (a map of the packs: nowhere, it is read-only).
pub(super) fn save_dir(e: &Editor, d: &MapDocument) -> Option<PathBuf> {
    let m = d.model()?;
    if m.built {
        return Some(built_dir(e, &d.name));
    }

    Some(kit_map_dir(&e.settings_ref().kit_projects_dir().join("raw_data"), &d.name))
}

/// Where a built map (a pack map of a game without kit maps) is saved: the projects' `working_data/terrain/battles/<map>` (a campaign map's `working_data/terrain/campaigns/<map>`).
pub(crate) fn built_dir(e: &Editor, name: &str) -> PathBuf {
    let working = e.settings_ref().kit_projects_dir().join("working_data/terrain");
    match map_kind(name) {
        (MapKind::Campaign, n) => working.join("campaigns").join(n),
        _ => working.join("battles").join(name.strip_suffix(wce_map_view::maps::GAME_FILES).unwrap_or(name)),
    }
}

/// A built map's files: its saved copy's, else the packs' folder's.
pub(super) fn built_files(i: &OpenInputs, folder: &str) -> Result<wce_terrain_io::MapFiles, String> {
    if let Some(dir) = i.built.as_ref().filter(|d| !i.as_shipped && d.join(BUILT_LF).is_file()) {
        return wce_terrain_io::MapFiles::from_dir(dir).map_err(|e| e.to_string());
    }

    let files = i.files.as_ref().ok_or("no game files")?;
    let prefix = format!("{folder}/");
    let mut out = vec![];
    for p in files.list(&prefix, "") {
        out.push((p[prefix.len()..].to_owned(), files.read(&p)?));
    }

    Ok(wce_terrain_io::MapFiles::from_bytes(out))
}

/// The kit with the battle tile database (its `raw_data`).
pub(super) fn database_root(e: &Editor) -> Option<PathBuf> {
    // A whole kit first (battle and campaign databases: decompiling a pack's tile reads both); a project with only a battle database
    // copied into it would make every pack tile fail.
    let roots = kit_roots(e);
    let has = |r: &PathBuf, kind: &str| r.join(format!("terrain/tiles/{kind}/_tile_database")).is_dir();
    roots.iter().find(|r| has(r, "battle") && has(r, "campaign")).or_else(|| roots.iter().find(|r| has(r, "battle"))).cloned()
}

/// The land nearest the map's centre (a sample above the sea, on a grid of about 256 a side), where a map's view starts: the campaign
/// map's centre is the Aegean, a view of fog and water. None for a map all under the sea.
pub(super) fn land_near_centre(lf: &wce_scene::render_scene::LfMap) -> Option<Float3> {
    const ABOVE_SEA: f32 = 20.0;
    let v = lf.values.read();
    let stride = (lf.nx.max(lf.nz) / 256).max(1);
    let (ci, cj) = (-lf.x0 / lf.step, -lf.z0 / lf.dz());
    (0..lf.nz)
        .step_by(stride as usize)
        .flat_map(|j| (0..lf.nx).step_by(stride as usize).map(move |i| (i, j)))
        .map(|(i, j)| (lf.x0 + i as f32 * lf.step, lf.z0 + j as f32 * lf.dz(), (i as f32 - ci).powi(2) + (j as f32 - cj).powi(2)))
        .map(|(x, z, d)| (x, z, d, lf.height_in(&v, x, z)))
        .filter(|&(.., h)| h > ABOVE_SEA)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(x, z, _, h)| Float3::new(x, h, z))
}

/// A model's field as the map context's: the same samples, shared.
pub(super) fn lf_field(f: &wce_terrain::paged::PagedU16) -> LfField {
    LfField::shared(f.grid().clone())
}

/// Reads a map (a worker's job).
pub(super) fn open_map(i: &OpenInputs) -> Result<Loaded, String> {
    if let Some(x) = &i.extract {
        x.run(&i.name, i.files.as_deref().ok_or("no game files")?, &i.db)
            .map_err(|err| format!("{} can't be made a project from the packs' files: {err}", i.name))?;
    }

    let packs_folder = game_map_folder(&i.name, i.game_dir);
    let mut db = match (&packs_folder, &i.packs) {
        // A map of the packs names the packs' tiles (a mod's among them): read with their database.
        (Some(_), Some(p)) => p
            .raw()
            .ok()
            .and_then(|r| TileDatabase::load(&r.join(database_dir(map_kind(&i.name).0))).ok())
            .map_or_else(|| i.db.clone(), Arc::new),
        _ => i.db.clone(),
    };

    let mut fill = None;
    let mut game_placements = false;
    let (mut placed, locations, source, model, sea, messages) = match packs_folder {
        Some(folder) => {
            let (mut placed, locations) = load_map(&i.name, i.game_dir, &i.raw, &db, i.files.as_deref())?;
            let sea = i.files.as_ref().and_then(|f| built_lf_heights("lf_sea_height_map", |n| f.read(&format!("{folder}/{n}")).ok()));
            // A game without kit maps: the built files are the model (its LF the one shown: a saved copy's edits).
            let model = match &i.built {
                Some(_) => {
                    let mut m = wce_terrain_io::built::read(&i.name, &built_files(i, &folder)?).map_err(|e| e.to_string())?;
                    if let Some(f) = m.lf(LfRole::Land) {
                        Arc::make_mut(&mut placed).lf = Some(lf_field(f.get()));
                    }

                    // The placements the model has (a saved copy's edits).
                    if let Some(list) = &m.tile_list {
                        let lf = placed.lf.clone();
                        placed = Arc::new(wce_tile::battle_map::context::PlacedMap::from_tile_list(&i.name, list.get(), &db, lf));
                    }

                    // Attila's: painted by the cell, over the placements as they are.
                    if wce_terrain_io::built::painted(&m) {
                        db = Arc::new(db.with_own_colours());
                        let unknown = wce_terrain_io::built::add_cells(&mut m, &db)?;
                        if unknown > 0 {
                            log::warn(format!("terrain open {}: {unknown} placements of tiles the packs' database does not have", i.name));
                        }

                        fill = m.tile_list.as_ref().and_then(|l| Some(crate::refill::FillInputs::of(&m)?.shipped_fill(l.get())));
                    }

                    Some(m)
                }

                None => None,
            };

            (placed, locations, MapSource::Packs(folder), model, sea, vec![])
        }

        // A kit map: its files into the model, the model filled as BOB fills the files (the same fill runs again after an edit).
        None => {
            let dir = kit_map_dir(&i.raw, &i.name);
            let files = wce_terrain_io::MapFiles::from_dir(&dir).map_err(|e| e.to_string())?;
            let model = wce_terrain_io::attila::read(map_kind(&i.name).1, map_kind(&i.name).0, &files).map_err(|e| e.to_string())?;
            log::info(format!("terrain open {}: model read, {}", i.name, wce_foundation::heap::note()));
            let inputs = crate::refill::FillInputs::of(&model).ok_or_else(|| format!("{}: no tile_map.png", dir.display()))?;
            let inputs = inputs.with_game(&model, || game_tile_map(i));
            game_placements = inputs.opens_with_the_games();
            let (placed, messages, cached, shown) = inputs.fill_cached(&db, &i.name);
            fill = shown;
            log::info(format!(
                "terrain open {}: filled{}, {}",
                i.name,
                if game_placements {
                    " (the game's placements)"
                } else if cached {
                    " (from the cache)"
                } else {
                    ""
                },
                wce_foundation::heap::note()
            ));
            let sea = model.lf(LfRole::Sea).map(|f| lf_field(f.get()));
            (Arc::new(placed), None, MapSource::Kit(dir), Some(model), sea, messages)
        }
    };

    // The sea tiles stand on the map's sea LF (the Tile tool's map context keeps them on a flat -20 m).
    Arc::make_mut(&mut placed).sea_lf = sea;

    // The placements' climates by index as the game reads them: its tile database in the packs (a mod's, TDD's ninth campaign climate
    // `wasteland`, Mordor's), past the kit's. With the kit's alone the index had no name: Mordor's mountains took the default climate's
    // light rock (TDD capture of 2026-11-21: the game's dark `mordor_a`).
    if let Some(files) = i.files.as_deref() {
        let kind = if map_kind(&i.name).0 == MapKind::Campaign { "campaign" } else { "battle" };
        let packs = wce_tile_editor::climate_db::effective_climates(wce_formats::tile_climate::ClimateList::default(), kind, Some(files));
        let names: Vec<String> = packs.climates.iter().map(|c| c.name.clone()).collect();
        let known = &placed.climates;
        if names.len() > known.len() && names.iter().zip(known).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
            log::info(format!("terrain open {}: climates past the kit's from the packs' database: {:?}", i.name, &names[known.len()..]));
            Arc::make_mut(&mut placed).climates = names;
        }
    }

    // The LF's metres come from the selected database settings, even when the map resources are a saved project copy.
    let kind = map_kind(&i.name).0;
    if let Some((h, o)) = i.render_lf {
        let m = Arc::make_mut(&mut placed);
        (m.lf_height, m.vertical_offset) = (h, o);
    }

    let roads = if kind == MapKind::Campaign { campaign_roads(i, None) } else { None };
    let movement = roads.as_ref().and_then(|r| {
        let source = wce_terrain_io::attila::start::CampaignSource::open(i.files.clone()?, i.game, i.install.clone()).ok()?;
        Some(Arc::new(wce_terrain_io::attila::movement::Movement::new(r.hex.clone(), &source)))
    });
    let world = (kind == MapKind::Campaign)
        .then(|| i.files.as_ref()?.read(&format!("campaign_maps/{}/map_data.esf", map_kind(&i.name).1)).ok())
        .flatten()
        .and_then(|b| wce_terrain_io::attila::cities::world_bounds(&b));
    if kind == MapKind::Campaign {
        log::info(format!("terrain open {}: the world {world:?} (map_data.esf)", i.name));
    }

    let start = if model.is_some() { read_start(i, false) } else { Ok(None) };
    let restored_from = i.restored_from.clone();
    let forest = match &model {
        Some(m) if kind == MapKind::Campaign => {
            let game = |path: &str| i.files.as_ref()?.read(path).ok();
            let working = i.start.working();
            let places = (&*working, &*i.start.projects, &*i.roots);
            wce_terrain_editor::forest::ForestRead::new(map_kind(&i.name).1, m, places, restored_from.as_deref(), world, &game)
        }
        _ => Ok(None),
    };
    let from_project = match (&source, &i.built) {
        (MapSource::Kit(dir), _) => *dir == kit_map_dir(&i.start.projects, &i.name),
        (MapSource::Packs(_), Some(dir)) => !i.as_shipped && dir.join(BUILT_LF).is_file(),
        (MapSource::Packs(_), None) => false,
    };
    Ok(Loaded {
        from_project,
        name: i.name.clone(),
        source,
        model,
        placed,
        locations,
        db,
        messages,
        fill,
        game_placements,
        roads,
        movement,
        start,
        forest,
        restored_from,
        world,
    })
}

/// The open map goes when its project's folder is about to be made again (`clear_to_replace` asked about its edits).
fn close_replaced(e: &mut Editor, i: &OpenInputs) {
    let Some(x) = &i.extract else { return };
    let dir = kit_map_dir(&x.raw, &i.name);
    let open =
        e.docs.of_tool(TERRAIN_TOOL_ID).filter(|&id| e.docs.find_as::<MapDocument>(id).is_some_and(|d| d.save_dir.as_ref() == Some(&dir)));
    if let Some(id) = open {
        e.close_document(id);
    }
}

impl TerrainTool {
    /// The kits' tile databases of a kind of map (battle, campaign) as one.
    pub(super) fn databases_of(&mut self, e: &Editor, roots: &[PathBuf], kind: MapKind) -> Result<Arc<TileDatabase>, String> {
        let files = e.files();
        let mount = files.as_ref().map_or(0, |f| f.mount_id());
        let slot = if kind == MapKind::Campaign { &mut self.campaign_db } else { &mut self.db };
        if let Some((r, m, db)) = slot.as_ref()
            && r == roots
            && *m == mount
        {
            return Ok(db.clone());
        }

        let folders: Vec<PathBuf> = roots.iter().map(|r| r.join(database_dir(kind))).filter(|f| f.is_dir()).collect();
        if folders.is_empty() {
            return Err(format!("no {} in the kits", database_dir(kind)));
        }

        let mut db = TileDatabase::load_layered(&folders.iter().map(PathBuf::as_path).collect::<Vec<_>>())?;
        if let Some(files) = files {
            let gone;
            (db, gone) = crate::game_tiles::GameTiles::read(files.as_ref()).without_orphans(db, roots);
            if gone > 0 {
                log::warn(format!(
                    "terrain: {gone} tile variations of the kits' databases are left out: no pack and no kit has their files (tiles deleted \
                     without their TILES entry?)"
                ));
            }
        }

        let db = Arc::new(db);
        *slot = Some((roots.to_vec(), mount, db.clone()));
        Ok(db)
    }

    /// The packs' tiles in the kit's layout, for the current packs.
    pub(super) fn prepare_packs(&mut self, e: &Editor) {
        let kits = wce_tile::sources::assembly_kit_roots(e.settings_ref());
        let stale = self.packs.as_ref().is_some_and(|t| e.vfs().is_none_or(|v| !t.same_sources(v, &kits)));
        if (self.packs.is_none() || stale)
            && let Some(vfs) = e.vfs().cloned()
        {
            // The Assembly Kits, not the projects' layout (decompiling reads the tile databases' settings of the first kit that has each;
            // a projects folder with one copied in is not a kit), none in Rome 2 (the packs' database then).
            let tree = Arc::new(PacksTree::new(vfs, kits, &e.settings_ref().paths().cache_dir().join("neighbours"), e.game().key));
            let t = tree.clone();
            self.provider = Some(Arc::new(move |location: &str, variation: &str| t.tile(location, variation)));
            self.packs = Some(tree);
        }
    }

    /// Whether a map is edited in its built form: a game's without kit maps (Rome 2), or a campaign map of the packs in a game with kit
    /// maps (a mod's: TDD's), whose tiles and database settings are the packs'.
    pub(super) fn opens_built(&self, e: &Editor, name: &str) -> bool {
        !e.game().features.kit_tiles || (name.starts_with(CAMPAIGN) && name.ends_with(wce_map_view::maps::GAME_FILES))
    }

    /// Whether a map of the packs is opened as a project made from them: a battle map in a game with kit maps, with the tile map
    /// `attila::from_packs` reads.
    pub(super) fn makes_project(&self, e: &Editor, name: &str) -> bool {
        let folder = game_map_folder(name, e.game().campaign_battle_map).filter(|_| !self.opens_built(e, name));
        let index = folder.and_then(|f| e.files()?.read(&format!("{f}/tile_map.index")).ok());
        index.is_some_and(|b| matches!(b.first_chunk::<4>().map(|v| u32::from_le_bytes(*v)), Some(8 | 9)))
    }

    /// The battle tile database a map made from the packs goes by: the projects' own tiles, the packs', the kits', in the colours the map
    /// is painted in (`source`: its `wce_source.xml`; none: it is to be made).
    fn packs_database(
        &mut self,
        e: &Editor,
        source: Option<&wce_terrain_io::attila::from_packs::Source>,
    ) -> Result<Arc<TileDatabase>, String> {
        let packs = self.packs.as_ref().ok_or("no game files")?.raw()?;
        let projects = e.settings_ref().kit_projects_dir().join("raw_data");
        let mut roots = kit_roots(e);
        // The first with settings gives the climates, by whose order the placements have them: the packs'.
        let first = roots.first() == Some(&projects) && !projects.join(database_dir(MapKind::Battle)).join("_settings.xml").is_file();
        roots.insert(usize::from(first), packs);
        let db = self.databases_of(e, &roots, MapKind::Battle)?;
        Ok(Arc::new(source.map_or_else(|| db.with_own_colours(), |s| s.colour(&db))))
    }

    /// What opening `name` needs, from the first place that has it (the projects first).
    pub(super) fn inputs(&mut self, e: &Editor, name: &str) -> Result<OpenInputs, String> {
        self.inputs_from(e, name, None, HowOpened::Look)
    }

    /// What opening `name` needs, from a place (none: as [`Self::inputs`]).
    pub(super) fn inputs_from(&mut self, e: &Editor, name: &str, origin: Option<&MapOrigin>, how: HowOpened) -> Result<OpenInputs, String> {
        self.prepare_packs(e);
        // With the packs' tile database (`PacksTree::raw`).
        if self.opens_built(e, name) {
            if game_map_folder(name, e.game().campaign_battle_map).is_none() {
                return Err(format!("{}: no kit maps; open one of the packs' (game files)", e.game().display_name));
            }

            let raw = self.packs.as_ref().ok_or("no game files")?.raw()?;
            let db = self.databases_of(e, std::slice::from_ref(&raw), map_kind(name).0)?;
            let render_lf = campaign_render_lf(std::slice::from_ref(&raw), map_kind(name).0);
            let built = Some(built_dir(e, name));
            return Ok(OpenInputs {
                name: name.to_owned(),
                game_dir: e.game().campaign_battle_map,
                roots: vec![raw.clone()],
                raw,
                db,
                render_lf,
                files: e.files(),
                packs: self.packs.clone(),
                built,
                as_shipped: origin == Some(&MapOrigin::Game),
                extract: None,
                game: e.game(),
                install: e.settings_ref().game_dir(),
                start: StartPlaces::of(e),
                restored_from: None,
            });
        }

        let projects = e.settings_ref().kit_projects_dir().join("raw_data");
        if how == HowOpened::Fresh && origin == Some(&MapOrigin::Game) && self.makes_project(e, name) {
            let folder = game_map_folder(name, e.game().campaign_battle_map).ok_or("not a map of the packs")?;
            let db = self.packs_database(e, None)?;
            let kits = e.settings_ref().assembly_kit_raw_dirs();
            let extract = Some(extract::Extract { folder, raw: projects.clone(), kits });
            let name = map_shown(name, e.game().campaign_battle_map);
            return Ok(OpenInputs { name, extract, ..self.kit_inputs(e, projects, db, None) });
        }

        let roots = kit_roots(e);
        let has = |r: &PathBuf| kit_map_dir(r, name).join("tile_map.png").is_file();
        let raw = match origin {
            Some(MapOrigin::Project) => Some(projects).filter(has),
            Some(MapOrigin::Kit(raw)) => Some(raw.clone()).filter(has),
            _ => roots.iter().find(|r| has(r)).cloned(),
        };
        let raw = raw.or_else(|| database_root(e)).ok_or("no Assembly Kit with a battle tile database in the settings")?;
        self.inputs_in(e, name, raw)
    }

    /// What reading the kit-layout map of a `raw_data` needs.
    fn inputs_in(&mut self, e: &Editor, name: &str, raw: PathBuf) -> Result<OpenInputs, String> {
        use wce_terrain_io::attila::from_packs::{SOURCE, Source};
        let source = std::fs::read(kit_map_dir(&raw, name).join(SOURCE)).ok().and_then(|b| Source::read(&b));
        let roots = kit_roots(e);
        // Every kit's tiles (a project's few and the Assembly Kit's): the project's database alone misses the map's tiles.
        let db = match &source {
            Some(s) => self.packs_database(e, Some(s))?,
            None => self.databases_of(e, &roots, map_kind(name).0)?,
        };
        let render_lf = campaign_render_lf(&roots, map_kind(name).0);
        Ok(OpenInputs { name: name.to_owned(), ..self.kit_inputs(e, raw, db, render_lf) })
    }

    fn kit_inputs(&self, e: &Editor, raw: PathBuf, db: Arc<TileDatabase>, render_lf: Option<(f64, f64)>) -> OpenInputs {
        OpenInputs {
            name: String::new(),
            game_dir: e.game().campaign_battle_map,
            roots: kit_roots(e),
            raw,
            db,
            render_lf,
            files: e.files(),
            packs: self.packs.clone(),
            built: None,
            as_shipped: false,
            extract: None,
            game: e.game(),
            install: e.settings_ref().game_dir(),
            start: StartPlaces::of(e),
            restored_from: None,
        }
    }

    /// Starts reading a map (the open map gives way: asked about first when it has unsaved changes, the read starts after the prompt's Save
    /// or Discard).
    pub(super) fn start_open(&mut self, e: &mut Editor, name: &str, origin: &MapOrigin, how: HowOpened) {
        let (again, from) = (name.to_owned(), origin.clone());
        let retry = Box::new(move |e: &mut Editor| {
            e.with_tool::<Self, _>(|t, e| {
                t.start_open(e, &again, &from, how);
                Ok(format!("reading {again}"))
            })
            .unwrap_or_else(|| Err("the Terrain tool is busy".to_owned()))
        });

        match e.clear_to_replace(TERRAIN_TOOL_ID, retry) {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => {
                e.status(&format!("Terrain: {err}"), true);
                self.status = err;
                return;
            }
        }

        match self.inputs_from(e, name, Some(origin), how) {
            Ok(i) => {
                close_replaced(e, &i);
                self.spawn_read(e, i);
            }

            Err(err) => {
                e.status(&format!("Terrain: {err}"), true);
                self.status = err;
            }
        }
    }

    /// Reads a map on a worker; `poll` takes the document in.
    pub(super) fn spawn_read(&mut self, e: &mut Editor, i: OpenInputs) {
        let name = i.name.clone();
        // A kit map is filled as BOB does: the campaign map's 2.9 million cells take a while.
        let kit = game_map_folder(&name, e.game().campaign_battle_map).is_none();
        self.busy = if i.extract.is_some() {
            format!("making a project of {name} from the packs' files")
        } else if kit {
            format!("reading {name} and filling it with tiles as BOB does")
        } else {
            format!("reading {name}")
        };

        self.busy_since = Some(std::time::Instant::now());
        e.status(&format!("Terrain: {}...", self.busy), false);
        self.worker = Some(Worker::spawn("terrain read", move || {
            let r = open_map(&i);
            if let (Err(err), Some(copy)) = (&r, &i.restored_from) {
                log::warn(format!(
                    "terrain: {name}'s autosave copy did not open ({err}); it stays in {} until the editor quits",
                    copy.display()
                ));
            }

            Job::Opened(r)
        }));
    }

    /// A map's autosave copy (`MapDocument::autosave_to`) read as the map: made whole, in the layout the map is read from (a kit map's
    /// `raw_data/terrain/...`, a built map's folder), then read on a worker like any open.
    pub(super) fn restore_map(&mut self, e: &mut Editor, copy: &Path, name: &str) -> Result<(), String> {
        if self.worker.is_some() {
            return Err(format!("the Terrain tool is busy ({})", self.busy));
        }

        let map = MapDocument::complete_autosave(copy)?;
        let mut i;
        if self.opens_built(e, name) {
            i = self.inputs(e, name)?;
            i.built = Some(map);
        } else {
            let raw = copy.join("raw_data");
            let dir = kit_map_dir(&raw, name);
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
            }

            std::fs::rename(&map, &dir).map_err(|err| format!("{}: {err}", dir.display()))?;
            self.prepare_packs(e);
            i = self.inputs_in(e, name, raw)?;
        }

        i.restored_from = Some(copy.to_path_buf());
        self.spawn_read(e, i);
        Ok(())
    }

    /// A document read: the tool's document in place of the open one (the view follows it). The open one was cleared when the read
    /// started; changes made to it during the read are asked about again.
    pub(super) fn adopt(&mut self, e: &mut Editor, d: Box<MapDocument>) {
        let mut d = d;
        d.save_dir = save_dir(e, &d);
        d.start.raw = Some(StartPlaces::of(e).projects);
        if let Err(err) = d.observe_save_destination() {
            self.status = err;
            return;
        }
        self.adopt_prepared(e, d);
    }

    pub(super) fn adopt_prepared(&mut self, e: &mut Editor, mut d: Box<MapDocument>) {
        if let Some(path) = &d.save_dir {
            match e.docs.destination_owner(path, e.docs.of_tool(TERRAIN_TOOL_ID)) {
                Ok(Some(id)) => {
                    self.status = format!("already open: {}", e.docs.find(id).map(|d| d.title()).unwrap_or_default());
                    return;
                }
                Ok(None) => {}
                Err(err) => {
                    self.status = err;
                    return;
                }
            }
        }
        if e.docs.of_tool(TERRAIN_TOOL_ID).and_then(|id| e.docs.find(id)).is_some_and(|old| old.modified()) {
            // The read map waits in the prompt's open; it comes back here when the open can go on at once.
            let held = std::rc::Rc::new(std::cell::RefCell::new(Some(d)));
            let waiting = held.clone();
            let retry = Box::new(move |e: &mut Editor| {
                let Some(d) = waiting.borrow_mut().take() else { return Err("the map was opened already".to_owned()) };
                let name = d.name.clone();
                e.with_tool::<Self, _>(|t, e| t.adopt_prepared(e, d))
                    .map(|()| format!("opened {name}"))
                    .ok_or_else(|| "the Terrain tool is busy".to_owned())
            });

            match e.clear_to_replace(TERRAIN_TOOL_ID, retry) {
                Ok(true) => {}
                Ok(false) => return,
                Err(err) => {
                    e.status(&format!("Terrain: {err}"), true);
                    self.status = err;
                    return;
                }
            }

            let Some(back) = held.borrow_mut().take() else { return };
            d = back;
        }

        self.status = format!("{}: {}", d.name, d.summary());
        self.take_start_season(&d);
        match e.replace_document(TERRAIN_TOOL_ID, d) {
            Ok(id) => self.start_view(e, id),
            Err(err) => e.status(&format!("Terrain: {err}"), true),
        }
    }

    /// Takes in what the workers finished.
    pub(super) fn poll(&mut self, e: &mut Editor) {
        let Some(worker) = &self.worker else { return };
        let job = match worker.poll() {
            Poll::Running => return,
            Poll::Done(job) => Some(job),
            Poll::Failed => None,
        };
        self.worker = None;
        let what = std::mem::take(&mut self.busy);
        let took = self.busy_since.take().map_or(0.0, |t| t.elapsed().as_secs_f64());
        let Some(job) = job else {
            self.building = 0;
            self.status = format!("{what} stopped (the log has why)");
            e.status(&format!("Terrain: {}", self.status), true);
            return;
        };

        match job {
            Job::Opened(Ok(l)) => {
                e.status(&format!("Terrain: {} read in {took:.0} s", l.name), false);
                self.adopt(e, l.document());
            }

            Job::Opened(Err(err)) => {
                e.status(&format!("Terrain: {err}"), true);
                self.status = err;
            }

            Job::Built(id, s) => {
                if e.docs.find(id).is_some() && e.docs.of_tool(TERRAIN_TOOL_ID) == Some(id) {
                    self.show(e, id, s);
                } else {
                    self.building = 0;
                }
            }

            Job::Start(id, read) => self.take_start(e, id, read),
        }
    }

    /// Opens a map and waits for its view (scripts).
    pub(super) fn open_now(&mut self, e: &mut Editor, name: &str, origin: &MapOrigin, how: HowOpened) -> Result<String, String> {
        let (again, from) = (name.to_owned(), origin.clone());
        let retry = Box::new(move |e: &mut Editor| {
            e.with_tool::<Self, _>(|t, e| t.open_now(e, &again, &from, how)).unwrap_or_else(|| Err("the Terrain tool is busy".to_owned()))
        });
        if !e.clear_to_replace(TERRAIN_TOOL_ID, retry)? {
            return Ok(format!("asking about the map's unsaved changes before opening {name}"));
        }

        let i = self.inputs_from(e, name, Some(origin), how)?;
        close_replaced(e, &i);
        let mut d = open_map(&i)?.document();
        d.save_dir = save_dir(e, &d);
        d.start.raw = Some(StartPlaces::of(e).projects);
        d.observe_save_destination()?;
        self.take_start_season(&d);
        let summary = format!("{}: {}", d.name, d.summary());
        let rq = self.request(e, &d).ok_or("no kit with a tile database")?;
        let id = e.replace_document(TERRAIN_TOOL_ID, d)?;
        let s = Box::new(Streamer::new(rq, e.files()));
        self.show(e, id, s);
        self.status.clone_from(&summary);
        Ok(summary)
    }
}
