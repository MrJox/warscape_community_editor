//! A campaign map's start: its roads, season, factions, fog, figures and props.

use super::*;

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add("terrain_roads", "terrain_roads [on|off]", "the Terrain tool: a campaign's roads drawn at its start's levels (its regions' buildings: on) or as the kit paints them (off); then what they are", |e, a| {
        with_terrain(e, |t, e| {
            let id = t.shown;
            let Some(d) = e.docs.find_as_mut::<MapDocument>(id) else { return CommandResult::fail("no map shown") };
            let Some(roads) = d.view_roads.clone() else { return CommandResult::fail("the shown map has no roads at a start (a campaign map; its startpos and db read)") };
            let was = d.roads_at_start;
            match a.first().map(String::as_str) {
                Some("on") => d.roads_at_start = true,
                Some("off") => d.roads_at_start = false,
                None => {}
                Some(_) => return CommandResult::fail("usage: terrain_roads [on|off]"),
            }

            let on = d.roads_at_start;
            let (swapped, farmed, first) = if on {
                let (m, s, f) = roads.apply(&d.placed);
                // The first few farmland tiles' cells (to look at them).
                let first: Vec<String> = m.placements.iter().zip(&d.placed.placements).filter(|(a, b)| a.location != b.location && a.location.to_lowercase().contains("farmland"))
                    .take(3).map(|(a, _)| format!("({}, {}) {}", a.x, a.y, a.location)).collect();
                (s, f, first)
            } else {
                (0, 0, vec![])
            };
            if on != was {
                t.start_view(e, id);
            }

            CommandResult::success(format!("roads at the start {}: roads a level {:?}, {swapped} road tiles upgraded, {farmed} tiles farmland{}", if on { "on" } else { "off" }, roads.level_counts(),
                if first.is_empty() { String::new() } else { format!(" (first at cells {})", first.join("; ")) }))
        })
    });

    c.add(
        "terrain_campaign_start",
        "terrain_campaign_start [edit]",
        "the Terrain tool: takes the campaign's start in as tables (edit: the kit's, or read out of its startpos; terrain_wait waits for it); then what the map has",
        |e, a| {
            with_terrain(e, |t, e| {
                match a.first().map(String::as_str) {
                    Some("edit") => return t.edit_start(e).map_or_else(|err| CommandResult::fail(&err), CommandResult::success),
                    None => {}
                    Some(_) => return CommandResult::fail("usage: terrain_campaign_start [edit]"),
                }

                let Some(d) = e.docs.find_as::<MapDocument>(t.shown) else { return CommandResult::fail("no map shown") };
                CommandResult::success(match d.start_tables() {
                    Some(tables) => format!(
                        "{}: {} tables, {} rows, startpos of {} KB",
                        tables.campaign,
                        tables.tables.len(),
                        tables.tables.values().map(|t| t.len()).sum::<usize>(),
                        d.start.made.as_ref().map_or(0, |m| m.startpos.len() / 1024)
                    ),
                    None => "the game's".to_owned(),
                })
            })
        },
    );

    c.add(
        "terrain_season",
        "terrain_season [sp|su|au|wi]",
        "the Terrain tool: a campaign map's season in the view (its ground textures and snow mask); then which",
        |e, a| {
            with_terrain(e, |t, e| {
                match a.first().map(String::as_str) {
                    Some(v @ ("sp" | "su" | "au" | "wi")) => t.set_season(e, v),
                    None => {}
                    Some(_) => return CommandResult::fail("usage: terrain_season [sp|su|au|wi]"),
                }

                let snow = e.scene.campaign_snow.as_ref().map_or("no snow mask".to_owned(), |s| format!("snow {}", s.mask));
                CommandResult::success(format!("season {} ({snow}, as of the last view)", t.season))
            })
        },
    );

    c.add(
        "terrain_faction",
        "terrain_faction [key]",
        "the Terrain tool: the faction a campaign map's borders and fog of war are for, as the panel's choice (none: the factions there are)",
        |e, a| {
            with_terrain(e, |t, e| {
                let keys: Vec<String> = t.lines.factions.iter().map(|f| f.key.clone()).collect();
                let Some(key) = a.first() else { return CommandResult::success(keys.join(", ")) };
                if !keys.contains(key) {
                    return CommandResult::fail(format!("no faction {key} (the map's: {})", keys.join(", ")));
                }
                let id = t.shown;
                let Some(name) = e.docs.find_as::<MapDocument>(id).map(|d| map_kind(&d.name).1.to_owned()) else {
                    return CommandResult::fail("no map shown");
                };
                t.lines.faction = Some(key.clone());
                t.lines.start(e, id, &name, Some(key.clone()));
                CommandResult::success(format!("borders and fog of war for {key}"))
            })
        },
    );

    c.add(
        "terrain_fog",
        "terrain_fog [on|off]",
        "the Terrain tool: a campaign map's fog of war at the start for the borders' faction (read on a worker); then whether it is shown",
        |e, a| {
            with_terrain(e, |t, e| {
                let on = match a.first().map(String::as_str) {
                    Some("on") => Some(true),
                    Some("off") => Some(false),
                    None => None,
                    Some(_) => return CommandResult::fail("usage: terrain_fog [on|off]"),
                };
                if let Some(on) = on
                    && on != t.lines.fog_on
                {
                    t.lines.fog_on = on;
                    let name = e.docs.find_as::<MapDocument>(t.shown).map(|d| map_kind(&d.name).1.to_owned());
                    if let Some(name) = name {
                        let pick = t.lines.faction.clone();
                        t.lines.start(e, t.shown, &name, pick);
                    }
                }

                CommandResult::success(format!(
                    "fog of war {} (loaded: {}, as of the last view)",
                    if t.lines.fog_on { "on" } else { "off" },
                    t.lines.fog.is_some()
                ))
            })
        },
    );

    c.add(
        "terrain_figures",
        "terrain_figures [on|off] [radius cells]",
        "the Terrain tool: the campaign start's armies, navies and agents near the camera: set, then how many it drew",
        |e, a| {
            with_terrain(e, |t, _| {
                for v in a {
                    match v.as_str() {
                        "on" => t.figures.on = true,
                        "off" => t.figures.on = false,
                        n => {
                            if let Ok(r) = n.parse() {
                                t.figures.radius_cells = r;
                            }
                        }
                    }
                }

                CommandResult::success(format!(
                    "start figures {}: {} of {} within {} cells (as of the last frame)",
                    if t.figures.on { "on" } else { "off" },
                    t.figures.count,
                    t.figures.total,
                    t.figures.radius_cells
                ))
            })
        },
    );

    c.add("terrain_props", "terrain_props [on|off] [radius cells]", "the Terrain tool: a campaign's prop models and trees near the camera: set, then how many it drew", |e, a| {
        with_terrain(e, |t, _| {
            for v in a {
                match v.as_str() {
                    "on" => t.props.on = true,
                    "off" => t.props.on = false,
                    n => {
                        if let Ok(r) = n.parse() {
                            t.props.radius_cells = r;
                        }
                    }
                }
            }

            // The trees' own heights against the ground they are stood on (the list's units): their median and spread.
            let mut d: Vec<f32> = t.props.heights.iter().map(|(y, g)| g - y).collect();
            d.sort_by(f32::total_cmp);
            let q = |f: f32| d.get(((d.len() as f32 * f) as usize).min(d.len().saturating_sub(1))).copied().unwrap_or(0.0);
            let mut r: Vec<f32> = t.props.heights.iter().filter(|(y, _)| y.abs() > 0.05).map(|(y, g)| g / y).collect();
            r.sort_by(f32::total_cmp);
            let rq = |f: f32| r.get(((r.len() as f32 * f) as usize).min(r.len().saturating_sub(1))).copied().unwrap_or(0.0);
            CommandResult::success(format!(
                "prop models {}: {} props ({} moving), {} trees (to 240 world units around the target), {} settlement buildings within {} cells, {} placed effects {:?} (the nearest: {:?}) (as of the last frame); ground - tree y (list units) 10/50/90 %: {:.3} {:.3} {:.3}; ground / tree y: {:.3} {:.3} {:.3}",
                if t.props.on { "on" } else { "off" }, t.props.count, t.props.animated_count, t.props.tree_count, t.props.city_count, t.props.radius_cells, t.props.effect_count, t.props.effect_names, t.props.effect_near, q(0.1), q(0.5), q(0.9), rq(0.1), rq(0.5), rq(0.9)
            ))
        })
    });
}
