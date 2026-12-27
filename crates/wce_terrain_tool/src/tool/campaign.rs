//! What the view has of a campaign map alone: its sea colour, snow, camera, roads at the start, lighting and season.

use super::*;

/// A campaign map's sea colour (`terrain/campaigns/<map>/lf_sea_colour.dds` in the packs) over the map's cells in the view's frame: the
/// game's campaign water shader colours its sea from it (`waterplane.hlsl` campaign: `s_lf_colour` at the world position over
/// `g_wp_world_size`, v from the north). None for a battle map, or without the file.
pub(super) fn campaign_sea(e: &Editor, id: DocumentId, s: &Streamer) -> Option<wce_scene::render_scene::CampaignSea> {
    let d = e.docs.find_as::<MapDocument>(id)?;
    let (MapKind::Campaign, name) = map_kind(&d.name) else { return None };
    let colour = format!("terrain/campaigns/{name}/lf_sea_colour.dds");
    e.files().filter(|f| f.exists(&colour))?;
    let f = s.frame();
    let (w, h) = (f64::from(f.map.width), f64::from(f.map.height));
    let (sw, ne) = (f.from_map.apply(0.0, h), f.from_map.apply(w, 0.0));
    let size = [(ne.0 - sw.0) as f32, (ne.1 - sw.1) as f32];
    (size[0] > 0.0 && size[1] > 0.0).then_some(wce_scene::render_scene::CampaignSea { colour, corner: [sw.0 as f32, sw.1 as f32], size })
}

/// A campaign map's season snow (`terrain/campaigns/<map>/snow_mask_<season>.dds` at climate stage 0, `snow_mask_<season><stage>.dds`
/// after, in the packs: Attila ships spring's 1 to 4, autumn's 3 and 4, winter's 1 and 3 and plain) over the map's
/// cells in the view's frame, with the campaign climates' `snow` group (`terrain/textures/campaign/default/snow`) at the kit's
/// `blend_pixel_scale` for it (620 without the kit's `_settings.xml`). None for a battle map, or a season without a mask.
pub(super) fn campaign_snow(e: &Editor, id: DocumentId, s: &Streamer, season: &str) -> Option<wce_scene::render_scene::CampaignSnow> {
    let d = e.docs.find_as::<MapDocument>(id)?;
    let (MapKind::Campaign, name) = map_kind(&d.name) else { return None };
    // The climate stage's mask as the weather node names them (fn 0x118f6360, code 0x1191d1e0 - 0x1191d4a0): stage 0 the season's own
    // (`snow_mask_wi`), stage n after it `snow_mask_<season><n>`. RenderDoc (the user's captures, 2026-11-18): the game's mask texture
    // (`s_mask_map`, R8G8 2032 x 1441) is `snow_mask_wi` exactly in a winter turn at stage 0, and empty on turn 1 in spring (Attila
    // ships no `snow_mask_sp`): the snowy peaks of its spring are the terrain's own textures. (Before: stage + 1, `snow_mask_sp1` on
    // turn 1.) A stage's missing mask falls back to the stages below it, then the season's own
    // (`TERRAIN_SCENE_NODE::set_current_season_index`).
    let stage = d.view_roads.as_ref().and_then(|r| r.climate_stage).unwrap_or(0);
    let files = e.files()?;
    let names: Vec<String> = (1..=stage)
        .rev()
        .map(|n| format!("terrain/campaigns/{name}/snow_mask_{season}{n}.dds"))
        .chain([format!("terrain/campaigns/{name}/snow_mask_{season}.dds")])
        .collect();
    let mask = names.into_iter().find(|m| files.exists(m))?;
    let pixel_scale = kit_roots(e)
        .iter()
        .find_map(|r| wce_formats::tile_climate::ClimateList::load(&r.join(database_dir(MapKind::Campaign)).join("_settings.xml")).ok())
        .and_then(|c| c.find("default").and_then(|d| d.find("snow")).map(|t| t.blend_pixel_scale as f32))
        .filter(|&v| v > 0.0)
        .unwrap_or(620.0);
    let f = s.frame();
    let (w, h) = (f64::from(f.map.width), f64::from(f.map.height));
    let (sw, ne) = (f.from_map.apply(0.0, h), f.from_map.apply(w, 0.0));
    let size = [(ne.0 - sw.0) as f32, (ne.1 - sw.1) as f32];
    (size[0] > 0.0 && size[1] > 0.0).then(|| wce_scene::render_scene::CampaignSnow {
        mask,
        corner: [sw.0 as f32, sw.1 as f32],
        size,
        group: "terrain/textures/campaign/default/snow".to_owned(),
        season: season.to_owned(),
        pixel_scale,
    })
}

/// The game's campaign camera from its `campaign_variables`: the limits and the lens.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CampaignCamera {
    /// `camera_minimum_distance`, `camera_maximum_distance`, `camera_minimum_tilt_angle`, `camera_maximum_tilt_angle` (the tilts from
    /// straight down, given as below the horizon); the game's own when the table has none (`MapFacts::campaign_camera_milli`: Rome
    /// 2's), else none.
    pub(super) limits: Option<[f32; 4]>,

    /// `camera_fov`, `camera_near_z`, `camera_far_z` (radians, world units; `CAMPAIGN_CAMERA`'s constructor), when it has all three.
    pub(super) lens: Option<[f32; 3]>,
}

/// The shown campaign map's camera (`CampaignCamera`), read on a worker.
pub(super) fn campaign_camera_limits(e: &Editor) -> Arc<std::sync::OnceLock<CampaignCamera>> {
    let cell = Arc::new(std::sync::OnceLock::new());
    let fallback = e.game().map.campaign_camera_milli.map(|v| v.map(|x| x as f32 / 1000.0));
    let game = e.game();
    let Some(files) = e.files() else {
        let _ = cell.set(CampaignCamera { limits: fallback, lens: None });
        return cell;
    };
    let out = cell.clone();
    std::thread::spawn(move || {
        let camera = (|| {
            let rows = CampaignSource::open(files, game, None).ok()?.rows("campaign_variables_tables");
            let value = |key: &str| {
                rows.iter().find(|r| r.get("variable_key").is_some_and(|v| v == key)).and_then(|r| r.get("value")?.parse::<f32>().ok())
            };
            // The tilts are from straight down (Attila's capture F1: 0.349 from it at its least, the table's 0.35), the limits' below the
            // horizon: the most below it is a quarter turn less the least from down.
            let limits = (|| {
                let (least, most) = (value("camera_minimum_tilt_angle")?, value("camera_maximum_tilt_angle")?);
                let quarter = std::f32::consts::FRAC_PI_2;
                Some([value("camera_minimum_distance")?, value("camera_maximum_distance")?, quarter - most, quarter - least])
            })();
            let lens = (|| Some([value("camera_fov")?, value("camera_near_z")?, value("camera_far_z")?]))()
                .filter(|[fov, near, far]| *fov > 0.0 && *near > 0.0 && far > near);
            Some(CampaignCamera { limits, lens })
        })()
        .unwrap_or_default();
        let camera = CampaignCamera { limits: camera.limits.or(fallback), ..camera };
        wce_foundation::log::info(format!(
            "terrain: the campaign camera's limits (distance, tilt): {:?}, lens (fov, near, far): {:?}",
            camera.limits, camera.lens
        ));
        let _ = out.set(camera);
    });
    cell
}

/// A campaign's roads at its start (`wce_terrain_io::attila::roads`): its map's `map_data.esf`, its campaign's startpos
/// (`wce_terrain_io::attila::start`), `tile_upgrades.xml` (the first of the projects and the kits that has it, then the packs') and the db. None when one is missing (logged). `made`: the
/// start to show instead of the game's.
pub(super) fn campaign_roads(
    i: &OpenInputs,
    made: Option<Arc<wce_terrain_io::attila::start::CampaignStart>>,
) -> Option<Arc<wce_terrain_io::attila::roads::CampaignRoads>> {
    let started = std::time::Instant::now();
    let (_, name) = map_kind(&i.name);
    let r = (|| {
        let files = i.files.as_ref().ok_or("no game files")?;
        let source = CampaignSource::open(files.clone(), i.game, i.install.clone())?.with_start(made);
        let start = source.start(name)?;
        log::info(format!("terrain open {}: the start of campaign {}", i.name, start.campaign));
        let tables = wce_terrain_io::attila::roads::RoadTables::read(&source, &start.campaign);
        let map_data = source.map_file(name, "map_data.esf")?;
        let startpos = start.startpos;
        const UPGRADES: &str = "terrain/tiles/campaign/tile_upgrades.xml";
        let upgrades = wce_tile::sources::first_file(&i.roots, UPGRADES)
            .and_then(|p| std::fs::read(p).ok())
            .or_else(|| files.read(UPGRADES).ok().map(|b| b.to_vec()))
            .ok_or("no tile_upgrades.xml")?;
        let dynamic = source.map_file(name, "dynamic_resources.esf").ok();
        let ppd = source.map_file(name, "pathfinding.ppd").ok();
        wce_terrain_io::attila::roads::read(&map_data, &startpos, &upgrades, &tables, dynamic.as_deref(), ppd.as_deref())
    })();
    match r {
        Ok(roads) => {
            log::info(format!(
                "terrain open {}: roads at the start, roads a level {:?}; farmland areas {} of {}; season {:?}, climate stage {:?} ({:.1} s)",
                i.name,
                roads.level_counts(),
                roads.areas_on,
                roads.areas_on + roads.areas_off,
                roads.start_season,
                roads.climate_stage,
                started.elapsed().as_secs_f64()
            ));
            for note in &roads.notes {
                log::warn(format!("terrain open {}: {note}", i.name));
            }

            Some(Arc::new(roads))
        }

        Err(e) => {
            log::warn(format!("terrain open {}: no roads at the start: {e}", i.name));
            None
        }
    }
}

impl TerrainTool {
    /// The map lit by a weather of the climate at its centre: the first day, dry `.environment` of `weather/<climate>/` in the packs
    /// (ASSUMPTION: a stand-in for the Tile tool's weather choice through the kit's variation database, not shared yet).
    pub(super) fn light(&mut self, e: &mut Editor, id: DocumentId) {
        let Some(d) = e.docs.find_as::<MapDocument>(id) else { return };
        self.lighting = None;
        // A campaign map: its own lighting, as the game has it (`environment_collection.xml`'s spheres and global lighting, each
        // resolved for the season and climate stage and blended at the camera: `lighting::CampaignLighting`). A battle weather drew
        // its ground dark and blue.
        if let (MapKind::Campaign, name) = map_kind(&d.name)
            && let Some(files) = e.files()
        {
            let dir = format!("terrain/campaigns/{name}");
            let frame = d.terry_frame;
            // The climate stage as the snow masks' (`campaign_snow`): 0 the season's own file, n its `<season><n>` one (TDD ships
            // `europe_sp` and `europe_sp1` to `sp4`: five stages; both its startpos and Attila's start at 0).
            let n = d.view_roads.as_ref().and_then(|r| r.climate_stage).unwrap_or(0);
            let season = ["sp", "su", "au", "wi"].iter().position(|s| *s == self.season).unwrap_or(1);
            if self.weather.is_none()
                && let Some(mut l) = crate::lighting::CampaignLighting::load(&*files, &dir, season, n, frame)
            {
                log::info(format!("terrain: the map's lighting spheres ({})", l.summary()));
                l.update(e);
                self.lighting = Some(l);
                return;
            }

            // Rome 2's: `light_grid.xml`, the season's files blended bilinearly at the camera.
            let cells = (d.placed.width, d.placed.height);
            if self.weather.is_none()
                && let Some(mut l) = crate::lighting::CampaignLighting::load_grid(&*files, &dir, season, frame, cells)
            {
                log::info(format!("terrain: the map's lighting grid ({})", l.summary()));
                l.update(e);
                self.lighting = Some(l);
                return;
            }

            // The chosen weather, else (a map without a collection or a grid) the folder's season
            // lighting (`environment/summer.lighting`; ASSUMPTION: `default.environment` hazed the view), else the folder's
            // `default.environment`.
            let season_name = match self.season.as_str() {
                "sp" => "spring",
                "au" => "autumn",
                "wi" => "winter",
                _ => "summer",
            };
            let file = self
                .weather
                .clone()
                .filter(|f| files.exists(f))
                .or_else(|| Some(format!("{dir}/environment/{season_name}.lighting")).filter(|f| files.exists(f)))
                .or_else(|| Some(format!("{dir}/default.environment")).filter(|f| files.exists(f)));
            if let Some(file) = file {
                match e.set_weather_preview(Some(&file)) {
                    Ok(_) => log::info(format!("terrain: the map's lighting {file}")),
                    Err(err) => e.status(&format!("the map's lighting: {err}"), true),
                }

                return;
            }
        }

        let Some(d) = e.docs.find_as::<MapDocument>(id) else { return };
        let m = &d.placed;
        let (cx, cy) = ((m.width / 2) as i32, (m.height / 2) as i32);
        let climate = m
            .placements
            .iter()
            .find(|p| {
                let r = p.rect();
                r[0] <= cx && cx < r[2] && r[1] <= cy && cy < r[3]
            })
            .and_then(|p| m.climate_of(p))
            .map(str::to_lowercase);
        let Some(files) = e.files() else { return };
        let pick = |folder: &str| {
            let mut v: Vec<String> = files.list(&format!("weather/{folder}/"), ".environment");
            v.sort();
            v.iter().find(|f| f.contains("/day/") && f.contains("/dry/")).or_else(|| v.first()).cloned()
        };

        let Some(file) = climate.as_deref().and_then(pick).or_else(|| pick("rome_med")) else { return };
        match e.set_weather_preview(Some(&file)) {
            Ok(_) => log::info(format!("terrain: the map's weather {file}")),
            Err(err) => e.status(&format!("the map's weather: {err}"), true),
        }
    }

    /// A campaign map's weathers: its folder's lighting files (`lighting/`, `environment/`) and `default.environment`.
    pub(super) fn campaign_weathers(e: &Editor, d: &MapDocument) -> Vec<String> {
        let (MapKind::Campaign, name) = map_kind(&d.name) else { return vec![] };
        let Some(files) = e.files() else { return vec![] };
        let dir = format!("terrain/campaigns/{name}");
        let mut v: Vec<String> = ["lighting", "environment"]
            .iter()
            .flat_map(|f| files.list(&format!("{dir}/{f}/"), ".lighting"))
            .map(|s| s.to_owned())
            .collect();
        v.sort();
        v.extend(Some(format!("{dir}/default.environment")).filter(|f| files.exists(f)));
        v
    }

    /// A campaign map's weather in the view (none: the season's global lighting); the view lit again.
    pub(super) fn set_weather(&mut self, e: &mut Editor, weather: Option<String>) {
        if self.weather != weather {
            self.weather = weather;
            let id = self.shown;
            if id != 0 {
                self.light(e, id);
            }
        }
    }

    /// A campaign map opened: the view's season is its start's (the startpos's calendar; Attila's main campaign spring).
    pub(super) fn take_start_season(&mut self, d: &MapDocument) {
        const SEASONS: [&str; 4] = ["sp", "su", "au", "wi"];
        if let Some(k) = d.view_roads.as_ref().and_then(|r| r.start_season).filter(|&k| k < 4) {
            SEASONS[k as usize].clone_into(&mut self.season);
        }
    }

    /// A campaign map's season in the view: its ground textures and snow (the view built again when it changes).
    pub(super) fn set_season(&mut self, e: &mut Editor, season: &str) {
        if self.season != season {
            season.clone_into(&mut self.season);
            let id = self.shown;
            if id != 0 {
                self.start_view(e, id);
            }
        }
    }

    /// A campaign map's "roads at the start" switch (the view built again when it changes).
    pub(super) fn draw_roads_control(&mut self, e: &mut Editor) {
        let id = self.shown;
        if e.docs.find_as::<MapDocument>(id).is_some_and(|d| map_kind(&d.name).0 == MapKind::Campaign) {
            const SEASONS: [(&str, &str); 4] = [("sp", "spring"), ("su", "summer"), ("au", "autumn"), ("wi", "winter")];
            let mut k = SEASONS.iter().position(|x| x.0 == self.season).unwrap_or(1) as i32;
            if gui::combo("season##terrain_season", &mut k, &SEASONS.iter().map(|x| x.1).collect::<Vec<_>>()) {
                self.set_season(e, SEASONS[k.clamp(0, 3) as usize].0);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "The campaign map's season in the view: the ground's textures of that season and the map's snow mask of the season and climate stage (snow_mask_<season><stage + 1>.dds, the terrain resolve's snow layer). The view only.",
                );
            }

            let weathers = e.docs.find_as::<MapDocument>(id).map(|d| Self::campaign_weathers(e, d)).unwrap_or_default();
            let mut names = vec!["automatic (the season's)".to_owned()];
            names.extend(weathers.iter().map(|w| w.rsplit('/').next().unwrap_or(w).to_owned()));
            let mut k = self.weather.as_ref().and_then(|w| weathers.iter().position(|x| x == w)).map_or(0, |p| p as i32 + 1);
            if gui::combo("weather##terrain_weather", &mut k, &names.iter().map(String::as_str).collect::<Vec<_>>()) {
                let pick = if k <= 0 { None } else { weathers.get(k as usize - 1).cloned() };
                self.set_weather(e, pick);
            }

            if gui::is_item_hovered() {
                gui::set_tooltip(
                    "The campaign map's weather: its lighting files (lighting/<climate>_<season>[n], environment/<season>) or default.environment. Automatic: as the game lights the campaign, environment_collection.xml's spheres blended at the camera over its global lighting, each file of the view's season and climate stage.",
                );
            }

            // The borders' faction: their colours are the diplomacy's towards it (own, allied, at war, neutral, rebels).
            if !self.lines.factions.is_empty() {
                let keys: Vec<&str> = self.lines.factions.iter().map(|f| f.key.as_str()).collect();
                let mut k = self.lines.faction.as_deref().and_then(|f| keys.iter().position(|x| *x == f)).unwrap_or(0) as i32;
                if gui::combo("borders for##terrain_faction", &mut k, &keys) {
                    let pick = keys.get(k.max(0) as usize).map(|s| (*s).to_owned());
                    if pick != self.lines.faction {
                        self.lines.faction.clone_from(&pick);
                        let name = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned());
                        if let Some(name) = name {
                            self.lines.start(e, id, &name, pick);
                        }
                    }
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(
                        "The faction the campaign map's borders are drawn for, as the game draws the player's: own orange, allied blue, at war red, neutral grey, rebels black (the startpos's diplomacy). The view only.",
                    );
                }

                let mut fog = self.lines.fog_on;
                if gui::checkbox("fog of war at the start##terrain_fog", &mut fog) {
                    self.lines.fog_on = fog;
                    let name = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned());
                    if let Some(name) = name {
                        let pick = self.lines.faction.clone();
                        self.lines.start(e, id, &name, pick);
                    }
                }

                if gui::is_item_hovered() {
                    gui::set_tooltip(
                        "The faction's fog of war on the campaign's first turn, as the game builds it from the startpos (hidden land dark, explored land darkened, what it sees lit; the shroud's clouds over the hidden). Off: all revealed. The view only.",
                    );
                }
            }

            // The automatic lighting's files at the camera, with their weights.
            if self.weather.is_none()
                && let Some(l) = &self.lighting
            {
                for (name, w) in l.readout(e) {
                    gui::text_disabled(&format!("{:>3.0} %  {name}", w * 100.0));
                }
            }
        }

        let Some(d) = e.docs.find_as_mut::<MapDocument>(id).filter(|d| d.view_roads.is_some()) else { return };
        let mut on = d.roads_at_start;
        if gui::checkbox("roads and farmland at the campaign's start (farmland: one possible start)", &mut on) {
            d.roads_at_start = on;
            self.start_view(e, id);
        }

        if gui::is_item_hovered() {
            gui::set_tooltip(
                "The road and farmland tiles at a new campaign's start: each pathfinding.ppd road at the level its regions' buildings give it \
                (campaign_map_roads, tile_upgrades.xml). The farmland is one possible start: the game seeds it at random on every new campaign, \
                shown here with a fixed seed. Off: the kit's tiles, as BOB places them. The view only: the map's files keep the kit's tiles.",
            );
        }
    }
}
