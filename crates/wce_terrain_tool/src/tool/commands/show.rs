//! Opening a map, the view of it and waiting for it.

use super::*;

impl TerrainTool {
    /// What a script asks to open: a map by its name, from a place it says or the first that has it. The projects' copy of a map of the packs
    /// opens unless `fresh` is said (nobody is asked in a script), and `campaign` alone is the game's, only looked at.
    fn map_asked(&mut self, e: &Editor, name: &str, words: &[String]) -> Result<(String, MapOrigin, HowOpened), String> {
        self.maps.refresh(e, true);
        let place = words.iter().map(String::as_str).find(|w| ["project", "kit", "game"].contains(w));
        if name == "campaign" && place.is_none() {
            return Ok((wce_map_view::maps::GAME_MAP.to_owned(), MapOrigin::Game, HowOpened::Look));
        }

        let name = if name == "campaign" { wce_map_view::maps::GAME_MAP } else { name };
        let (found, origin) =
            self.maps.find(name, place).ok_or_else(|| format!("no map {name}{}", place.map_or(String::new(), |p| format!(" ({p})"))))?;
        if origin == MapOrigin::Game
            && !words.iter().any(|w| w == "fresh")
            && let Some((_, own)) = self.project_copy(e, &found)
        {
            return Ok((own, MapOrigin::Project, HowOpened::Fresh));
        }

        Ok((found, origin, HowOpened::Fresh))
    }
}

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_maps",
        "terrain_maps [text]",
        "the Terrain tool: the map list as it shows it (the name and, in brackets, where the map is read from), those containing the text",
        |e, a| {
            let filter = a.first().map(|f| f.to_lowercase()).unwrap_or_default();
            with_terrain(e, |t, e| {
                t.maps.refresh(e, true);
                let shown: Vec<String> = t.maps.labels().into_iter().filter(|l| l.to_lowercase().contains(&filter)).collect();
                CommandResult::success(format!("{} maps: {}", shown.len(), shown.join("; ")))
            })
        },
    );

    c.add(
        "terrain_open",
        "terrain_open <map | campaign> [project|kit|game] [fresh]",
        "the Terrain tool: open a battle map (the map list's name; `campaign`: the game's campaign battle map) and show it",
        |e, a| {
            let Some(name) = a.first() else {
                return CommandResult::fail("usage: terrain_open <map | campaign> [project|kit|game] [fresh]");
            };
            with_terrain(e, |t, e| {
                let (want, origin, how) = match t.map_asked(e, name, &a[1..]) {
                    Ok(m) => m,
                    Err(err) => return CommandResult::fail(err),
                };
                match t.open_now(e, &want, &origin, how) {
                    Ok(s) => CommandResult::success(s),
                    Err(err) => CommandResult::fail(err),
                }
            })
        },
    );

    c.add(
        "terrain_page",
        "terrain_page campaign|export",
        "the Terrain tool: shows a page of its panel; the left button selects",
        |e, a| {
            let page = match a.first().map(String::as_str) {
                Some("campaign") => Page::Campaign,
                Some("export") => Page::Export,
                _ => return CommandResult::fail("usage: terrain_page campaign|export"),
            };
            with_terrain(e, |t, e| {
                t.set_page(page);
                e.pending_focus = Some("Terrain".to_owned());
                CommandResult::success("")
            })
        },
    );

    c.add(
        "terrain_tiles",
        "terrain_tiles <tile_map|climate|culture|nogo|layout|trees|snow[_au]|season_autumn...|place|built|off>",
        "the Terrain tool: what a chip of the mode strip gives the left button to (a layer to paint, tiles to place); its settings in the Inspector",
        |e, a| {
            let Some(name) = a.first().cloned() else { return CommandResult::fail("usage: terrain_tiles <layer|place|built|off>") };
            with_terrain(e, |t, e| {
                let model = e.docs.find_as::<MapDocument>(t.shown).and_then(|d| d.model());
                let layers: Vec<_> = model.map(|m| m.layers.iter().map(|l| l.0.clone()).collect()).unwrap_or_default();
                let by = match name.as_str() {
                    "off" => None,
                    "place" => Some(TilesBy::Place),
                    "built" => Some(TilesBy::Built),
                    _ => match layers.iter().find(|r| key(r) == name) {
                        Some(role) => Some(TilesBy::Layer(role.clone())),
                        None if name == "nogo" => Some(TilesBy::NewNoGo),
                        None => {
                            let of: Vec<String> = layers.iter().map(key).collect();
                            return CommandResult::fail(format!("no such layer on the shown map: {}", of.join(", ")));
                        }
                    },
                };
                // (A map shown just now goes to its first page before.)
                t.follow_page(e);
                if !t.set_tiles(e, by) {
                    return CommandResult::fail("the shown map has none of these to edit");
                }
                e.pending_focus = Some("Inspector".to_owned());
                CommandResult::success("")
            })
        },
    );

    c.add(
        "terrain_start",
        "terrain_start <map | campaign> [project|kit|game] [fresh]",
        "the Terrain tool: what its Open button does (the map read on a worker); `terrain_wait` for the view",
        |e, a| {
            let Some(name) = a.first() else {
                return CommandResult::fail("usage: terrain_start <map | campaign> [project|kit|game] [fresh]");
            };
            with_terrain(e, |t, e| {
                let (want, origin, how) = match t.map_asked(e, name, &a[1..]) {
                    Ok(m) => m,
                    Err(err) => return CommandResult::fail(err),
                };
                t.start_open(e, &want, &origin, how);
                CommandResult::success(format!("{}{}", t.busy, t.status))
            })
        },
    );

    c.add(
        "terrain_wait",
        "terrain_wait [seconds]",
        "the Terrain tool: waits until what Open started is shown (the workers polled as the frames would)",
        |e, a| {
            let limit = a.first().and_then(|v| v.parse::<f64>().ok()).unwrap_or(600.0);
            with_terrain(e, |t, e| {
                let t0 = std::time::Instant::now();
                while t.worker.is_some() && t0.elapsed().as_secs_f64() < limit {
                    t.poll(e);
                    // The start of the campaign just shown, as the next frame would.
                    t.read_game_start(e);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }

                CommandResult::success(format!(
                    "after {:.1} s: shown {}, busy '{}', status '{}'",
                    t0.elapsed().as_secs_f64(),
                    t.shown,
                    t.busy,
                    t.status
                ))
            })
        },
    );

    c.add("terrain_settle", "terrain_settle [all]", "the Terrain tool: wait until the map's chunks around the camera are on the scene (a campaign's settlements and borders read too); says what it has (all: every tile it could not open)", |e, a| {
        let all = a.first().is_some_and(|v| v == "all");
        with_terrain(e, |t, e| {
            if t.view.streamer.is_none() {
                return CommandResult::fail("no map shown");
            }

            t.view.settle(e, &t.rings);
            // A campaign map's settlements and borders are read on workers (the startpos takes seconds): waited for, so that a
            // script's next frames draw them (the props' update starts the settlements' read and builds the models once read).
            let mut late = vec![];
            if t.shown != 0
                && let Some(name) = e.docs.find_as::<MapDocument>(t.shown).filter(|d| map_kind(&d.name).0 == MapKind::Campaign).map(|d| map_kind(&d.name).1.to_owned())
            {
                let max = std::time::Duration::from_secs(60);
                let frame = t.view.frame();
                let view = &t.view;
                t.props.sight = t.lines.sight.clone();
                t.props.update(e, t.shown, frame.clone(), &|x, z| view.ground_so_far(x, z), view.tiles_loaded(), &t.outline);
                if !t.props.wait_cities(max) {
                    late.push("the settlements");
                }
                // The borders first: the figures are for their faction (read with the old one, they were read again for the new one
                // a few frames after the wait, and a script's shot missed them).
                if !t.lines.wait(e, t.shown, &name, max) {
                    late.push("the borders");
                }
                t.figures.player = t.lines.shown.as_ref().filter(|(d, f)| *d == t.shown && !f.is_empty()).map(|(_, f)| f.clone());
                t.figures.sight = t.lines.sight.clone();
                t.figures.update(e, t.shown, frame.clone(), &|x, z| view.ground_at(x, z), t.season == "wi");
                if !t.figures.wait(max) {
                    late.push("the start's figures");
                }
                t.props.update(e, t.shown, frame, &|x, z| view.ground_so_far(x, z), view.tiles_loaded(), &t.outline);
            }
            let late = if late.is_empty() { String::new() } else { format!("; still reading {}", late.join(" and ")) };
            let failed = t.view.streamer.as_ref().map(|s| s.failed()).unwrap_or_default();
            let note = if failed.is_empty() { String::new() } else { format!("; could not open: {}", failed.iter().take(if all { usize::MAX } else { 4 }).cloned().collect::<Vec<_>>().join("; ")) };
            CommandResult::success(format!("{}{note}{late}", t.view.status))
        })
    });

    c.add("terrain_map_layer", "terrain_map_layer <n> [ground|off] [opacity]", "the Terrain tool: the Map panel shows its n-th layer (0 the LF, 1 the placements, then the kit map's cell layers), on the ground or not", |e, a| {
        let Some(k) = a.first().and_then(|v| v.parse::<usize>().ok()) else { return CommandResult::fail("usage: terrain_map_layer <n>") };
        let drape = a.get(1).map(|v| v == "ground");
        let opacity = a.get(2).and_then(|v| v.parse::<f32>().ok());
        with_terrain(e, |t, _| {
            t.map_panel.set_layer(k);
            if let Some(on) = drape {
                t.map_panel.drape = on;
            }

            if let Some(o) = opacity {
                t.map_panel.opacity = o.clamp(0.05, 1.0);
            }

            CommandResult::success(format!("Map panel layer {k}{}", if t.map_panel.drape { ", on the ground" } else { "" }))
        })
    });

    c.add(
        "terrain_weather",
        "terrain_weather [list | auto | <file or file name>]",
        "the Terrain tool: the map's weather in the view (a campaign map's lighting files, auto: the season's global lighting; a battle map's the packs' environments, auto: its climate's day); then which",
        |e, a| {
            with_terrain(e, |t, e| {
                let Some(d) = e.docs.find_as::<MapDocument>(t.shown) else { return CommandResult::fail("no map shown") };
                let campaign = map_kind(&d.name).0 == MapKind::Campaign;
                let weathers = TerrainTool::view_weathers(e, d);
                match a.first().map(String::as_str) {
                    None => {}
                    Some("list") => return CommandResult::success(weathers.join("; ")),
                    Some("auto") => t.set_weather(e, None),
                    Some(w) => match weathers.iter().find(|x| x.as_str() == w || x.ends_with(&format!("/{w}"))) {
                        Some(f) => t.set_weather(e, Some(f.clone())),
                        None => return CommandResult::fail(format!("no weather {w} (terrain_weather list)")),
                    },
                }

                let weights = t.lighting.as_ref().map(|l| format!("; at the camera: {}", l.weights_note(e))).unwrap_or_default();
                let lit = e.weather_preview().unwrap_or("none").to_owned();
                let automatic = || if campaign { "automatic (the season's global lighting)".to_owned() } else { format!("automatic ({lit})") };
                CommandResult::success(format!("weather {}{weights}", t.weather.clone().unwrap_or_else(automatic)))
            })
        },
    );

    c.add("terrain_layout", "terrain_layout [on|off] [radius cells]", "the Terrain tool: the campaign layout guide (layout_map.png's legend colours outlined near the camera): set, then how many cells it drew", |e, a| {
        with_terrain(e, |t, _| {
            for v in a {
                match v.as_str() {
                    "on" => t.layout.on = true,
                    "off" => t.layout.on = false,
                    n => {
                        if let Ok(r) = n.parse() {
                            t.layout.radius_cells = r;
                        }
                    }
                }
            }

            CommandResult::success(format!("layout guide {}: {} cells within {} cells (as of the last frame)", if t.layout.on { "on" } else { "off" }, t.layout.cells_drawn, t.layout.radius_cells))
        })
    });

    c.add(
        "terrain_view",
        "terrain_view <distance> [near mid far [ground]]",
        "the Terrain tool: the camera's view distance (scene units) and the rings (cells)",
        |e, a| {
            let Some(d) = a.first().and_then(|v| v.parse::<f32>().ok()) else {
                return CommandResult::fail("usage: terrain_view <distance> [near mid far [ground]]");
            };
            let rings: Vec<i32> = a[1..].iter().filter_map(|v| v.parse().ok()).collect();
            with_terrain(e, |t, _| {
                t.rings.view_distance = d.max(GAME_FAR_PLANE);
                if let [near, mid, far, ..] = rings[..] {
                    (t.rings.near, t.rings.mid, t.rings.far) = (near, mid, far);
                }

                if let Some(&ground) = rings.get(3) {
                    t.rings.ground = ground;
                }

                // Given rings hold for both kinds of map (a script may set them before it opens one).
                if !rings.is_empty() {
                    t.rings_other = t.rings;
                    t.rings_edited = [true, true];
                }

                t.view.set_rings(&t.rings);
                CommandResult::success(format!(
                    "view distance {}, rings {} / {} / {} / {}",
                    t.rings.view_distance, t.rings.near, t.rings.mid, t.rings.ground, t.rings.far
                ))
            })
        },
    );

    c.add(
        "terrain_cam_game",
        "terrain_cam_game <eye x y z> <forward x y z>",
        "the Terrain tool: a campaign map's camera where the game's is (its campaign world's units, as a capture's `camera_VS_PS`: the \
         eye and the view's forward axis, docs/plans/campaign_tilemap.md)",
        |e, a| {
            let v: Vec<f64> = a.iter().filter_map(|x| x.parse().ok()).collect();
            if v.len() != 6 || a.len() != 6 {
                return CommandResult::fail("usage: terrain_cam_game <eye x y z> <forward x y z>");
            }

            with_terrain(e, |t, e| {
                let Some(d) = e.docs.find_as::<MapDocument>(t.shown) else { return CommandResult::fail("no map shown") };
                if map_kind(&d.name).0 != MapKind::Campaign {
                    return CommandResult::fail("not a campaign map");
                }

                // The game's world is the `.terry`'s with z times the stretch (from the map's south-west corner, as both are); the
                // scene's y is the world's over the frame's unit (the sea at 0).
                let tf = d.terry_frame;
                let scene = |x: f64, y: f64, z: f64| {
                    let (sx, sz) = tf.to_frame(x, z / tf.z_stretch);
                    Float3::new(sx as f32, (y / tf.unit) as f32, sz as f32)
                };
                let eye = scene(v[0], v[1], v[2]);
                // The target where the view meets the sea's height, else 10 world units on (a view up or level).
                let reach = if v[4] < -1e-6 { (v[1] / -v[4]).min(400.0) } else { 10.0 };
                let target = scene(v[0] + v[3] * reach, v[1] + v[4] * reach, v[2] + v[5] * reach);
                e.viewport.set_mode(wce_editor_core::camera_controller::CameraMode::Orbit);
                let cam = wce_scene::camera::Camera { eye, target, ..e.viewport.camera() };
                e.viewport.controller().set_camera(&cam);
                CommandResult::success(format!(
                    "camera at {:.1} {:.1} {:.1}, looking at {:.1} {:.1} {:.1}",
                    eye.x, eye.y, eye.z, target.x, target.y, target.z
                ))
            })
        },
    );
}
