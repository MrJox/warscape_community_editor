//! The terrain brushes: heights, ground, water and its rivers, roads, vegetation, and their checks.

use super::*;
use crate::settings::TileSettings;

/// `f` on the biome area under a ground point (`a`: x, z), or the one selected.
fn on_biome_area(e: &mut Editor, a: &[String], f: fn(&mut TileTool, &mut Editor, usize) -> Result<String, String>) -> CommandResult {
    let at = a.first().and_then(|v| number(v)).zip(a.get(1).and_then(|v| number(v)));
    with_tile(e, |t, e| {
        let area = match at {
            Some((x, z)) => document(e)
                .and_then(|d| d.tile().biome_areas().into_iter().find(|b| wce_tile::biomes::inside(&b.points, x, z)).map(|b| b.elem)),
            None => t.selected_biome_area(e).map(|b| b.elem),
        };
        match area {
            Some(elem) => f(t, e, elem).map_or_else(fail, ok),
            None => fail("no biome area there, and none selected"),
        }
    })
}

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "brush",
        "brush <radius m> [strength] [falloff] [flatten height m] [paint strength 0..1]",
        "set the terrain brush's radius (1..500 m), strength, falloff (0..1), Flatten's height and paint strength",
        |e, a| {
            let Some(r) = a.first().and_then(|x| number(x)) else {
                return fail("usage: brush <radius m> [strength] [falloff] [flatten height m] [paint strength 0..1]");
            };
            with_tile(e, |t, _| {
                t.brushes.brush.radius_m = r.clamp(1.0, 500.0);
                if let Some(v) = a.get(1).and_then(|x| number(x)) {
                    t.brushes.brush.strength = v;
                }

                if let Some(v) = a.get(2).and_then(|x| number(x)) {
                    t.brushes.brush.falloff = v.clamp(0.0, 1.0);
                }

                if let Some(v) = a.get(3).and_then(|x| number(x)) {
                    t.brushes.brush.flatten_height = v;
                }

                if let Some(v) = a.get(4).and_then(|x| number(x)) {
                    t.brushes.brush.opacity = v.clamp(0.0, 1.0);
                }

                ok("")
            })
        },
    );

    c.add("brush_pinch", "brush_pinch <crease -1..1>", "the Pinch brush's crease along its line", |e, a| {
        let Some(v) = a.first().and_then(|x| number(x)) else { return fail("usage: brush_pinch <crease -1..1>") };
        with_tile(e, |t, _| {
            t.brushes.brush.pinch_crease = v.clamp(-1.0, 1.0);
            ok("")
        })
    });

    c.add("brush_terrace", "brush_terrace <step m> [sharpness 0..1]", "the Terrace brush's step and sharpness", |e, a| {
        let Some(step) = a.first().and_then(|x| number(x)) else { return fail("usage: brush_terrace <step m> [sharpness 0..1]") };
        with_tile(e, |t, _| {
            t.brushes.brush.terrace_step_m = step.clamp(0.1, 100.0);
            if let Some(v) = a.get(1).and_then(|x| number(x)) {
                t.brushes.brush.terrace_sharpness = v.clamp(0.0, 1.0);
            }

            ok("")
        })
    });

    c.add("brush_smooth", "brush_smooth <strength 0..1>", "the Smooth brushes' strength (the heights' and Smooth textures')", |e, a| {
        let Some(v) = a.first().and_then(|x| number(x)) else { return fail("usage: brush_smooth <strength 0..1>") };
        with_tile(e, |t, _| {
            t.brushes.brush.smooth_strength = v.clamp(0.0, 1.0);
            ok("")
        })
    });

    c.add("paint", "paint raise|lower|smooth|flatten|level|noise|stamp|terrace|pinch <x m> <z m> <steps> [open]", "a sculpt brush stroke at a point of the tile (one undo entry); open: the stroke goes on (as while the mouse is held), the next call without it ends it", |e, a| {
        with_doc(e, |t, e| {
            let parsed = (a.len() >= 4).then(|| Some((number(&a[1])?, number(&a[2])?, number(&a[3])?))).flatten();
            let Some((x, z, n)) = parsed else { return fail("usage: paint raise|lower|smooth|flatten|level|noise|stamp|terrace|pinch <x m> <z m> <steps> [open]") };
            let kind = match a[0].as_str() {
                "raise" => BrushKind::Raise,
                "lower" => BrushKind::Lower,
                "smooth" => BrushKind::Smooth,
                "flatten" => BrushKind::Flatten,
                "level" => BrushKind::Level,
                "noise" => BrushKind::Noise,
                "stamp" => BrushKind::Stamp,
                "terrace" => BrushKind::Terrace,
                "pinch" => BrushKind::Pinch,
                other => return fail(format!("unknown brush '{other}'")),
            };

            let d = document(e).expect("a tile");
            if !d.project().has_height() {
                return fail("no height map");
            }

            for _ in 0..n as i32 {
                d.brush_step(kind, x, z, t.brushes.brush.clone(), 1.0 / 60.0);
            }

            if a.get(4).is_none_or(|w| w != "open") {
                d.end_stroke();
            }

            ok("")
        })
    });

    c.add("paint_ground", "paint_ground <group 0..3> <variation 0..3> <x m> <z m> <steps> [open]", "a paint stroke of the ground's textures at a point of the tile, with the brush's radius, strength and falloff (one undo entry; a Three Kingdoms tile's textures 1 to 4 are the groups' variation 0, 5 to 8 their variation 1); open: the stroke goes on, the next call without it ends it", |e, a| {
        with_doc(e, |t, e| {
            let parsed = (a.len() >= 5).then(|| Some((number(&a[0])?, number(&a[1])?, number(&a[2])?, number(&a[3])?, number(&a[4])?))).flatten();
            let Some((g, v, x, z, n)) = parsed.filter(|p| (0.0..4.0).contains(&p.0) && (0.0..4.0).contains(&p.1)) else {
                return fail("usage: paint_ground <group 0..3> <variation 0..3> <x m> <z m> <steps> [open]");
            };

            let d = document(e).expect("a tile");
            let channel = (g as u8) * 4 + v as u8;
            if let Some(why) = d.tile().no_such_texture(usize::from(channel)) {
                return fail(why);
            }

            let kind = BrushKind::Paint(channel);
            for _ in 0..n as i32 {
                d.brush_step(kind, x, z, t.brushes.brush.clone(), 1.0 / 60.0);
            }

            if a.get(5).is_none_or(|w| w != "open") {
                d.end_stroke();
            }

            if d.tile().blend_pixel_at(x, z).is_none() { fail("no blend map there") } else { ok("") }
        })
    });

    c.add("paint_whole_tile", "paint_whole_tile [<group 0..3> <variation 0..3>]", "paint the whole tile at once with the paint brush as it is set (its strength, mode and filters; default its texture), one undo entry", |e, a| {
        with_doc(e, |t, e| {
            let parsed = (a.len() >= 2).then(|| Some((number(&a[0])?, number(&a[1])?))).flatten().filter(|p| (0.0..4.0).contains(&p.0) && (0.0..4.0).contains(&p.1));
            let channel = match parsed {
                Some((g, v)) => g as u8 * 4 + v as u8,
                None if a.is_empty() => t.paint_channel,
                None => return fail("usage: paint_whole_tile [<group 0..3> <variation 0..3>]"),
            };

            let d = document(e).expect("a tile");
            d.paint_whole_tile(BrushKind::Paint(channel), &t.brushes.brush).map_or_else(fail, |changed| ok(if changed { "painted" } else { "nothing changed" }))
        })
    });

    c.add(
        "brush_curve",
        "brush_curve off | on | <preset> | <distance,weight>...",
        "the brushes' falloff curve: off (the falloff slider), on, a preset (smooth, linear, plateau, spike, hard) or its points",
        |e, a| {
            let Some(first) = a.first() else { return fail("usage: brush_curve off | on | <preset> | <distance,weight>...") };
            with_tile(e, |t, e| {
                let mut c = t.brushes.curve::<TileSettings>(e);
                match first.as_str() {
                    "off" => c.on = false,
                    "on" => c.on = true,
                    name => {
                        if let Some((_, points)) = wce_tile::falloff::PRESETS.iter().find(|(n, _)| *n == name) {
                            c.points = points.to_vec();
                        } else {
                            let parsed = a
                                .iter()
                                .map(|p| p.split_once(',').and_then(|(x, y)| Some([number(x)?, number(y)?])))
                                .collect::<Option<Vec<_>>>();
                            let Some(points) = parsed else { return fail(format!("not a preset or points: {}", a.join(" "))) };
                            c.points = wce_tile::falloff::FalloffCurve::from_points(&points).points;
                        }

                        c.on = true;
                    }
                }

                t.brushes.set_curve::<TileSettings>(e, c, true);
                ok("")
            })
        },
    );

    c.add(
        "brush_image",
        "brush_image off | <image file> [turn degrees | random]",
        "the height and paint brushes' image brush (a PNG or DDS whose brightness is the weight)",
        |e, a| {
            let Some(first) = a.first().cloned() else { return fail("usage: brush_image off | <image file> [turn degrees | random]") };
            with_tile(e, |t, e| {
                let mut b = t.brushes.image::<TileSettings>(e);
                if first == "off" {
                    b.on = false;
                } else {
                    (b.on, b.path) = (true, first.clone());
                    match a.get(1).map(String::as_str) {
                        Some("random") => b.random_angle = true,
                        Some(deg) => (b.random_angle, b.angle) = (false, number(deg).unwrap_or(0.0)),
                        None => {}
                    }
                }

                match t.brushes.set_image::<TileSettings>(e, b) {
                    Ok(()) => ok(""),
                    Err(why) => fail(why),
                }
            })
        },
    );

    c.add(
        "brush_paint",
        "brush_paint <group 0..3> <variation 0..3> [normal | flange [threshold] | rock | grouped [variation 0..3] | blur | smooth]",
        "what the paint brush lays (the entry's texture group and its variation) and how (TEd's Auto-Flange, Rock-painting)",
        |e, a| {
            let usage =
                "usage: brush_paint <group 0..3> <variation 0..3> [normal | flange [threshold] | rock | grouped [variation 0..3] | blur | smooth]";
            let parsed = (a.len() >= 2)
                .then(|| Some((number(&a[0])?, number(&a[1])?)))
                .flatten()
                .filter(|p| (0.0..4.0).contains(&p.0) && (0.0..4.0).contains(&p.1));
            let Some((g, v)) = parsed else { return fail(usage) };
            let value = a.get(3).and_then(|x| number(x));
            let threshold = value.map(|t| t.clamp(0.0, 0.95));
            let mode = match a.get(2).map(String::as_str) {
                None | Some("normal") => wce_tile::blend_field::PaintMode::Normal,
                Some("flange") => wce_tile::blend_field::PaintMode::AutoFlange { threshold: threshold.unwrap_or(0.0) },
                Some("rock") => wce_tile::blend_field::PaintMode::Rock,
                Some("grouped") => wce_tile::blend_field::PaintMode::Grouped { variation: value.map_or(1.5, |v| v.clamp(0.0, 3.0)) },
                Some("blur") => wce_tile::blend_field::PaintMode::Blur,
                Some("smooth") => wce_tile::blend_field::PaintMode::Smooth,
                Some(_) => return fail(usage),
            };

            let channel = g as u8 * 4 + v as u8;
            if let Some(d) = document(e) {
                if let Some(why) = d.tile().no_such_texture(usize::from(channel)) {
                    return fail(why);
                }

                let mixes = matches!(mode, wce_tile::blend_field::PaintMode::AutoFlange { .. } | wce_tile::blend_field::PaintMode::Grouped { .. });
                if mixes && d.tile().three_kingdoms_textures().is_some() {
                    return fail("a Three Kingdoms tile's textures have no variations to mix: normal, rock, blur or smooth");
                }
            }

            with_tile(e, |t, _| {
                t.paint_channel = channel;
                t.brushes.brush.paint_mode = mode;
                if let wce_tile::blend_field::PaintMode::AutoFlange { threshold } = mode {
                    t.flange_threshold = threshold;
                }

                ok("")
            })
        },
    );

    c.add(
        "brush_ground",
        "brush_ground <ground type | none>",
        "what the ground types brush paints (a name with spaces in quotes)",
        |e, a| {
            let ground = a.first().and_then(|n| {
                if n == "none" { Some(GROUND_ERASE) } else { GROUND_TYPES.iter().position(|(g, _)| g == n).map(|i| i as u8) }
            });
            let Some(ground) = ground else { return fail("usage: brush_ground <ground type | none>") };
            with_tile(e, |t, _| {
                t.ground_type = ground;
                ok("")
            })
        },
    );

    c.add(
        "paint_filter",
        "paint_filter off | height <min m> <max m> | slope <min deg> <max deg> | nogo",
        "the paint brush's Blendmap Filters (TEd's): where the paint lands",
        |e, a| {
            let usage = "usage: paint_filter off | height <min m> <max m> | slope <min deg> <max deg> | nogo";
            let range = (a.len() >= 3).then(|| Some([number(&a[1])?, number(&a[2])?])).flatten().filter(|r| r[0] <= r[1]);
            let what = a.first().cloned().unwrap_or_default();
            with_tile(e, |t, _| {
                match (what.as_str(), range) {
                    ("off", _) => (t.filter_height_on, t.filter_slope_on) = (false, false),
                    ("height", Some(r)) => (t.filter_height_on, t.filter_height) = (true, r),
                    ("slope", Some(r)) => (t.filter_slope_on, t.filter_slope) = (true, r),
                    ("nogo", _) => (t.filter_slope_on, t.filter_slope) = (true, [wce_tile::blend_field::NOGO_SLOPE_DEGREES, 90.0]),
                    _ => return fail(usage),
                }

                t.sync_paint_filter();
                ok("")
            })
        },
    );

    c.add(
        "paint_water_types",
        "paint_water_types [shallow from m] [deep from m]",
        "paint the water ground types from the water depth view's depth (one undo entry; the view must have shown)",
        |e, a| {
            let shallow = a.first().and_then(|x| number(x)).unwrap_or(0.3);
            let deep = a.get(1).and_then(|x| number(x)).unwrap_or(2.5).max(shallow);
            let Some(d) = document(e) else { return no_tile() };
            match d.paint_water_ground_types(shallow, deep) {
                Ok(n) => ok(format!("{n} pixel(s) changed")),
                Err(why) => fail(why),
            }
        },
    );

    c.add(
        "assert_water_depth",
        "assert_water_depth <x m> <z m> <min m> [max m]",
        "test: the water depth view's depth at a point of the tile (none: no water)",
        |e, a| {
            let parsed = (a.len() >= 3).then(|| Some((number(&a[0])?, number(&a[1])?, number(&a[2])?))).flatten();
            let (Some(d), Some((x, z, lo))) = (document(e), parsed) else {
                return fail("usage: assert_water_depth <x m> <z m> <min m> [max m]");
            };
            let hi = a.get(3).and_then(|v| number(v)).unwrap_or(f32::MAX);
            let t = d.tile();
            let Some(w) = t.water_depth() else { return fail("no water depth worked out (show the water view)") };
            let (ex, ez) = (t.extent_x() as f32, t.extent_z() as f32);
            let (i, j) = ((x / ex * (w.w - 1) as f32).round() as usize, (z / ez * (w.h - 1) as f32).round() as usize);
            let Some(&got) = w.depth.get(j.min(w.h - 1) * w.w + i.min(w.w - 1)) else { return fail("outside the tile") };
            if got.is_finite() && (lo..=hi).contains(&got) {
                ok(format!("{got:.2} m"))
            } else {
                fail(format!("depth {got:.2}, expected {lo} .. {hi}"))
            }
        },
    );

    c.add(
        "river_falls",
        "river_falls [<point> <drop m>]",
        "the selected river's point's waterfall drop (0: none; one undo entry); no argument: log its waterfalls (place, width, lip, foot)",
        |e, a| {
            let river = primary(e);
            let Some(d) = document(e) else { return no_tile() };
            let Some(r) = river.filter(|&r| d.tile().tscene().type_of(r) == "SplineRiverInstance") else { return fail("select a river") };
            if a.is_empty() {
                let falls = d.tile().river_falls(r);
                return ok(format!(
                    "{} waterfall(s){}",
                    falls.len(),
                    falls
                        .iter()
                        .map(|f| format!(
                            "\n  at ({:.1}, {:.1}) downstream ({:.2}, {:.2}) {:.1} m wide, lip {:.2} m, foot {:.2} m",
                            f.at[0], f.at[1], f.dir[0], f.dir[1], f.width, f.lip, f.foot
                        ))
                        .collect::<String>()
                ));
            }

            let (Some(p), Some(drop)) = (a.first().and_then(|v| v.parse::<usize>().ok()), a.get(1).and_then(|v| number(v))) else {
                return fail("usage: river_falls [<point> <drop m>]");
            };
            if d.set_river_falls(r, &[p], (drop > 0.0).then_some(f64::from(drop))) { ok("set") } else { fail("no such point") }
        },
    );

    c.add(
        "coast",
        "coast [off | <biome name> [seed <n>] [rocks|decals|dirt|plants <amount>]...]",
        "the sea tile's coast shore: off, or on with a shore biome (and its seed, amounts); no argument: log it, its coastline and its things",
        |e, a| {
            let Some(d) = document(e) else { return no_tile() };
            if a.is_empty() {
                let t = d.tile();
                return ok(match t.coast() {
                    None => format!("off (a sea tile: {})", t.is_sea_tile()),
                    Some(c) => {
                        let lines = t.coastline_lines().iter().map(|(l, a, b)| format!("\n  {l:.0} m from ({:.1}, {:.1}) to ({:.1}, {:.1})", a[0], a[1], b[0], b[1])).collect::<String>();
                        format!("{c:?}; {:.0} m of coastline, {} thing(s){lines}", t.coastline_length().unwrap_or(0.0), t.coast_item_count())
                    }
                });
            }

            if a[0] == "off" {
                d.set_coast(None);
                return ok("coast off");
            }

            let mut words = vec![];
            let mut c = d.tile().coast().cloned().unwrap_or_else(|| wce_tile::biomes::Coast::new(""));
            let mut i = 0;
            while i < a.len() {
                let (k, v) = (a[i].as_str(), a.get(i + 1).cloned().unwrap_or_default());
                match k {
                    "seed" => c.seed = v.parse().unwrap_or(0),
                    "rocks" => c.stones = v,
                    "decals" => c.decals = v,
                    "dirt" => c.bed_decals = v,
                    "plants" => c.reeds = v,
                    _ => {
                        words.push(a[i].clone());
                        i += 1;
                        continue;
                    }
                }

                i += 2;
            }

            if !words.is_empty() {
                c.biome = words.join(" ");
            }

            if c.biome.is_empty() {
                c.biome = d.tile().default_coast_biome().to_owned();
            }

            d.set_coast(Some(c.clone()));
            ok(format!("{c:?}"))
        },
    );

    c.add(
        "shores",
        "shores [list] [x0 z0 x1 z1]",
        "make the rivers' and lakes' shores now and log their reeds and stones (in a box: each one)",
        |e, a| {
            let Some(d) = document(e) else { return no_tile() };
            // `list`: as they are now, not made first.
            if a.first().is_none_or(|w| w != "list") {
                d.finish_shores();
            }

            let b = a.iter().filter_map(|v| number(v)).collect::<Vec<_>>();
            if b.len() == 4 {
                let items = d.tile().shore_items_in([b[0], b[1], b[2], b[3]]);
                return ok(format!("{} item(s):\n{}", items.len(), items.join("\n")));
            }

            let (reeds, stones) = d.tile().shore_counts();
            ok(format!(
                "{reeds} reed(s), {stones} stone(s), {} decal(s), {} splash(es)",
                d.tile().shore_decals(),
                d.tile().shore_splashes()
            ))
        },
    );

    c.add(
        "river_check",
        "river_check",
        "the rivers against the tile's river link targets: what does not join (logged, one line each)",
        |e, _| {
            let Some(d) = document(e) else { return no_tile() };
            let mut p = d.river_link_problems();
            p.extend(d.river_water_problems());
            ok(if p.is_empty() {
                "the rivers meet their link targets".to_owned()
            } else {
                p.into_iter().map(|p| p.message).collect::<Vec<_>>().join("\n")
            })
        },
    );

    c.add("assert_river_problems", "assert_river_problems <count>", "test: how many river link problems the tile has", |e, a| {
        let (Some(d), Some(n)) = (document(e), a.first().and_then(|x| x.parse::<usize>().ok())) else {
            return fail("usage: assert_river_problems <count>");
        };
        let p = d.river_link_problems();
        if p.len() == n {
            ok("")
        } else {
            fail(format!("{} problem(s): {}", p.len(), p.into_iter().map(|p| p.message).collect::<Vec<_>>().join("; ")))
        }
    });

    c.add(
        "river_fix",
        "river_fix <n>",
        "apply the fix of the tile's n-th river problem (river_check's order, from 0; the neighbour-seam problems follow): add the link, start a river from it, or match the neighbour's",
        |e, a| {
            let Some(n) = a.first().and_then(|x| x.parse::<usize>().ok()) else { return fail("usage: river_fix <n>") };
            let Some(id) = document(e).map(|d| d.id()) else { return no_tile() };
            with_tile(e, |t, e| {
                let d = e.docs.find_as::<TileDocument>(id).expect("a tile");
                let mut p = d.river_link_problems();
                p.extend(d.river_water_problems());
                if let Some(ends) = t.neighbour_river_ends(d) {
                    p.extend(d.river_seam_problems(&ends));
                }

                let Some(fix) = p.get(n).and_then(|p| p.fix.clone()) else { return fail(format!("problem {n} has no fix ({} problems)", p.len())) };
                t.apply_river_fix(e, id, fix);
                ok(t.status.clone())
            })
        },
    );

    c.add(
        "river_height",
        "river_height <point> <y m>",
        "set the selected river's point's water height (the file's metres; one undo entry)",
        |e, a| {
            let sel = primary(e);
            let (Some(i), Some(y)) = (a.first().and_then(|v| v.parse::<usize>().ok()), a.get(1).and_then(|v| number(v))) else {
                return fail("usage: river_height <point> <y m>");
            };
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            let g = d.next_gesture();
            match d.set_river_heights(r, &[(i, f64::from(y))], "Move river point height", g) {
                Ok(()) => ok(""),
                Err(why) => fail(why),
            }
        },
    );

    c.add("river_downhill", "river_downhill", "make the selected river's water run downhill (one undo entry)", |e, _| {
        let sel = primary(e);
        let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
        match d.make_river_downhill(r) {
            Ok(n) => ok(format!("{n} point(s) moved")),
            Err(why) => fail(why),
        }
    });

    c.add("river_reverse", "river_reverse", "reverse the selected river's points: its first is its last (one undo entry)", |e, _| {
        let sel = primary(e);
        let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
        match d.flip_spline(r) {
            Ok(()) => ok("reversed"),
            Err(why) => fail(why),
        }
    });

    c.add(
        "river_ramp",
        "river_ramp <width|flow_speed|foam_amount|terrain_offset> <from point> <to point> <from value> <to value>",
        "ramp a value over the selected river's points (width in the file's metres; one undo entry)",
        |e, a| {
            let sel = primary(e);
            let n = |i: usize| a.get(i).and_then(|v| number(v));
            let (Some(attr), Some(from), Some(to), Some(va), Some(vb)) =
                (a.first(), a.get(1).and_then(|v| v.parse::<usize>().ok()), a.get(2).and_then(|v| v.parse::<usize>().ok()), n(3), n(4))
            else {
                return fail("usage: river_ramp <attr> <from point> <to point> <from value> <to value>");
            };
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            match d.ramp_river(r, attr, from, to, f64::from(va), f64::from(vb)) {
                Ok(()) => ok(""),
                Err(why) => fail(why),
            }
        },
    );

    c.add(
        "set_attr",
        "set_attr <attribute> <value|->",
        "set an attribute of the selected element as the Inspector does (-: empty); one undo entry",
        |e, a| {
            let sel = primary(e);
            let (Some(attr), Some(value)) = (a.first(), a.get(1)) else { return fail("usage: set_attr <attribute> <value|->") };
            let value = if value == "-" { "" } else { value.as_str() };
            let (Some(d), Some(el)) = (document(e), sel) else { return fail("select an element") };
            if d.set_attribute(el, attr, value) { ok("") } else { fail("not set") }
        },
    );

    c.add(
        "water_at",
        "water_at <x m> <z m>",
        "log the water the tile has over a place (rivers, water planes, the sea) and the ground there",
        |e, a| {
            let n = |i: usize| a.get(i).and_then(|v| number(v));
            let (Some(x), Some(z)) = (n(0), n(1)) else { return fail("usage: water_at <x> <z>") };
            let Some(d) = document(e) else { return no_tile() };
            let t = d.tile();
            ok(format!(
                "water {:?}, ground {:.2}, {} river(s)",
                t.water_level(x, z),
                t.terrain_height(x, z),
                t.tscene().find_all("SplineRiverInstance").len()
            ))
        },
    );

    c.add(
        "river_tile_gen",
        "river_tile_gen <seed> [clear] [road=all|none|<link>]",
        "make the open tile's relief, its river from link to link and its road by a seed (clear: its instances taken away first; road: \
         the road from link to link, none (a ford instead, as on a tile with no road link), or from that road link alone over the river; one \
         undo entry)",
        |e, a| {
            use wce_tile_editor::tile_document::river_tile_gen::RiverTileRoad;
            const USAGE: &str = "usage: river_tile_gen <seed> [clear] [road=all|none|<link>]";
            let Some(seed) = a.first().and_then(|v| v.parse::<u64>().ok()) else { return fail(USAGE) };
            let clear = a.iter().skip(1).any(|v| v == "clear");
            let road = match a.iter().skip(1).find_map(|v| v.strip_prefix("road=")) {
                None | Some("all") => RiverTileRoad::LinkToLink,
                Some("none") => RiverTileRoad::None,
                Some(n) => match n.parse::<usize>() {
                    Ok(n) => RiverTileRoad::FromLink(n),
                    Err(_) => return fail(USAGE),
                },
            };
            let Some(d) = document(e) else { return no_tile() };
            match d.generate_river_tile(seed, clear, road) {
                Ok(made) => ok(made),
                Err(why) => fail(why),
            }
        },
    );

    c.add(
        "tile_gen",
        "tile_gen <seed> [profile] | tile_gen reroll <stage> | tile_gen seed <seed> | tile_gen set <stage> <key> <value|seed> | tile_gen \
         relief <units|seed> | tile_gen wait | tile_gen remove | tile_gen profiles | tile_gen batch <count> <tile set>... | tile_gen batch \
         cancel | tile_gen reject <tile> <variation>...",
        "generate the open tile by a seed with a profile of the tile generator (none named: the first for its tile set), its layers over \
         the tile's own; reroll one stage of a generated tile (the others kept); generate it again by another seed (its settings kept); \
         set a stage's setting over the profile's (a TOML value, else the words as a text; seed: the profile's again) or its relief, and generate it again; wait \
         for the Generate tile panel's run and lay it; remove the generated layers; list the profiles (one undo entry each; \
         docs/plans/tile_generator.md); batch: <count> new variations of every tile of the tile sets (Tile > Generate variations..., \
         waiting for it; review sheets in <projects>/tile_gen_review); reject: take back variations the generator made (moved to the \
         projects' backup)",
        |e, a| {
            const USAGE: &str = "usage: tile_gen <seed> [profile] | tile_gen reroll <stage> | tile_gen seed <seed> | tile_gen set <stage> \
                                 <key> <value|seed> | tile_gen relief <units|seed> | tile_gen wait | tile_gen remove | tile_gen profiles \
                                 | tile_gen batch <count> <tile set>... | tile_gen batch cancel | tile_gen reject <tile> <variation>...";
            if let Err(why) = crate::tool::can_make_tiles(e) {
                return fail(why);
            }

            match (a.first().map(String::as_str), a.get(1).map(String::as_str)) {
                (Some("batch"), Some("cancel")) => {
                    return with_tile(e, |t, _| if t.cancel_batch() { ok("stopping after the step under way") } else { fail("no batch runs") });
                }

                (Some("batch"), _) => {
                    let count = a.get(1).and_then(|v| v.parse::<u32>().ok());
                    let sets = a.iter().skip(2).cloned().collect::<Vec<_>>();
                    return with_tile(e, |t, e| {
                        // Waits for the run it started (the line runs again each frame until then).
                        if t.batch_running() {
                            return ok("").again();
                        }

                        if let Some(done) = t.take_batch_result() {
                            return done.map_or_else(fail, ok);
                        }

                        let Some(count) = count.filter(|_| !sets.is_empty()) else { return fail(USAGE) };
                        match t.start_batch(e, &sets, count, true) {
                            Ok(msg) => ok(msg).again(),
                            Err(why) => fail(why),
                        }
                    });
                }

                (Some("reject"), Some(tile)) if a.len() > 2 => {
                    let (tile, names) = (tile.to_owned(), a[2..].to_vec());
                    return with_tile(e, |t, e| t.reject_variations(e, &tile, &names).map_or_else(fail, ok));
                }

                (Some("reject"), _) => return fail(USAGE),
                _ => {}
            }

            if a.first().map(String::as_str) == Some("profiles") {
                let all = wce_tile::tile_gen::profile::profiles();
                return ok(all
                    .profiles
                    .iter()
                    .map(|p| format!("{} ({:?} units; {})", p.name, p.relief, p.tile_sets.join(" ")))
                    .collect::<Vec<_>>()
                    .join("; "));
            }

            let Some(d) = document(e) else { return no_tile() };
            let result = match a.first().map(String::as_str) {
                Some("reroll") => match a.get(1) {
                    Some(stage) => d.reroll_tile_stage(stage),
                    None => return fail(USAGE),
                },
                Some("remove") => return if d.remove_tile_gen() { ok("") } else { fail("the tile was not generated") },
                Some("wait") => match d.poll_tile_gen(true) {
                    Some(r) => r,
                    None => return ok("nothing was being generated"),
                },
                Some(what @ ("seed" | "set" | "relief")) => {
                    let Some(mut record) = d.tile_gen_record().cloned() else { return fail("the tile was not generated") };
                    match (what, a.get(1), a.get(2), a.get(3)) {
                        ("seed", Some(v), None, None) => match v.parse::<u64>() {
                            Ok(seed) => record.seed = seed,
                            Err(_) => return fail(USAGE),
                        },
                        ("relief", Some(v), None, None) if v == "seed" => record.relief = None,
                        ("relief", Some(v), None, None) => match v.parse::<f64>() {
                            Ok(r) => record.relief = Some(r),
                            Err(_) => return fail(USAGE),
                        },
                        ("set", Some(stage), Some(key), Some(v)) if v == "seed" => record.set(stage, key, None),
                        ("set", Some(stage), Some(key), Some(_)) => {
                            let text = a[3..].join(" ");
                            // A TOML value, else the words as a text (a biome's name).
                            let value = toml::from_str::<toml::Table>(&format!("v = {text}"))
                                .ok()
                                .and_then(|mut t| t.remove("v"))
                                .unwrap_or(toml::Value::String(text));
                            record.set(stage, key, Some(value));
                        }
                        _ => return fail(USAGE),
                    }

                    d.generate_tile_with(record)
                }
                Some(v) => match v.parse::<u64>() {
                    Ok(seed) => d.generate_tile(seed, a.get(1).map(String::as_str)),
                    Err(_) => return fail(USAGE),
                },
                None => return fail(USAGE),
            };
            match result {
                Ok(made) => ok(made),
                Err(why) => fail(why),
            }
        },
    );

    c.add(
        "generate_variations",
        "generate_variations [<tile set>...]",
        "Tile > Generate variations...: open the dialog (the tile sets named ticked; tile_gen batch runs a batch without it)",
        |e, a| {
            let sets = a.to_vec();
            with_tile(e, |t, e| {
                t.open_batch(e);
                t.tick_batch_sets(&sets);
                ok("")
            })
        },
    );

    c.add(
        "generate_panel",
        "generate_panel [close | profile <name> | seed <seed>]",
        "Tile > Generate tile...: show the Generate tile panel in the Inspector (close: hide it); choose its profile or seed as its \
         controls do (generated off the editor's thread once still; tile_gen wait lays it)",
        |e, a| {
            let what = a.first().cloned().unwrap_or_default();
            let arg = a.get(1).cloned();
            with_tile(e, |t, e| match (what.as_str(), arg) {
                ("close", None) => {
                    t.close_detail_panels();
                    ok("")
                }
                ("", None) => {
                    t.open_generate(e);
                    ok("")
                }
                ("profile", Some(name)) => t.generate_choose(e, Some(&name), None).map_or_else(fail, |()| ok("")),
                ("seed", Some(v)) => match v.parse::<u64>() {
                    Ok(seed) => t.generate_choose(e, None, Some(seed)).map_or_else(fail, |()| ok("")),
                    Err(_) => fail("usage: generate_panel seed <seed>"),
                },
                _ => fail("usage: generate_panel [close | profile <name> | seed <seed>]"),
            })
        },
    );

    c.add(
        "river_width",
        "river_width <point> <metres>",
        "set the selected river's point width to that much water as drawn (a width handle's drag; one undo entry)",
        |e, a| {
            let sel = primary(e);
            let (Some(pt), Some(m)) = (a.first().and_then(|v| v.parse::<usize>().ok()), a.get(1).and_then(|v| number(v))) else {
                return fail("usage: river_width <point> <metres>");
            };
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            let g = d.next_gesture();
            if d.set_river_point_width(r, pt, f64::from(m), g) { ok("") } else { fail("not a point of a river") }
        },
    );

    c.add(
        "river_widths_random",
        "river_widths_random <min %> <max %> <seed>",
        "randomize the selected river's point widths within the deviation by the seed (one undo entry)",
        |e, a| {
            let sel = primary(e);
            let n = |i: usize| a.get(i).and_then(|v| number(v));
            let (Some(lo), Some(hi), Some(seed)) = (n(0), n(1), a.get(2).and_then(|v| v.parse::<u64>().ok())) else {
                return fail("usage: river_widths_random <min %> <max %> <seed>");
            };
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            match d.randomize_river_widths(r, f64::from(lo), f64::from(hi), seed) {
                Ok(n) => ok(format!("{n} point width(s) randomized")),
                Err(why) => fail(why),
            }
        },
    );

    c.add("river_widths_reset", "river_widths_reset", "put the selected river's randomized widths back (one undo entry)", |e, _| {
        let sel = primary(e);
        let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
        match d.reset_river_widths(r) {
            Ok(n) => ok(format!("{n} point width(s) put back")),
            Err(why) => fail(why),
        }
    });

    c.add(
        "river_width_handles",
        "river_width_handles",
        "log the selected river's width handles: each point and its water's edges",
        |e, _| {
            let sel = primary(e);
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            let lines = d
                .tile()
                .river_width_handles(r)
                .iter()
                .enumerate()
                .map(|(i, (q, a, b))| {
                    format!(
                        "{i}: ({:.1}, {:.1}) edges ({:.1}, {:.1}) ({:.1}, {:.1}), {:.1} m",
                        q.x,
                        q.z,
                        a.x,
                        a.z,
                        b.x,
                        b.z,
                        (a.x - b.x).hypot(a.z - b.z)
                    )
                })
                .collect::<Vec<_>>();
            ok(lines.join("\n"))
        },
    );

    c.add("river_profile", "river_profile", "log the selected river's points along it: how far, the water, joined to a link", |e, _| {
        let sel = primary(e);
        let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
        let Some(p) = d.river_profile(r) else { return fail("not a river drawn") };
        // The shallowest place inside the tile: the water over the ground under its middle (the editor's metres).
        let (ex, ez) = (d.project().extent_x(), d.project().extent_z());
        let shallow = p
            .samples
            .iter()
            .filter(|s| s.x >= 0.0 && s.z >= 0.0 && s.x <= ex && s.z <= ez)
            .map(|s| (s.water - s.ground, s.along))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let points =
            p.points.iter().map(|q| format!("{}: {:.0} m, {:.2}{}", q.index, q.along, q.water, if q.locked { " (link)" } else { "" }));
        ok(format!(
            "{}; shallowest {}",
            points.collect::<Vec<_>>().join("; "),
            shallow.map_or("-".to_owned(), |(depth, at)| format!("{depth:.2} m deep at {at:.0} m"))
        ))
    });

    c.add("river_split", "river_split <point>", "split the selected river at a point (not an end) into two (one undo entry)", |e, a| {
        let sel = primary(e);
        let Some(i) = a.first().and_then(|v| v.parse::<usize>().ok()) else { return fail("usage: river_split <point>") };
        let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
        match d.split_river(r, i) {
            Ok(_) => ok(""),
            Err(why) => fail(why),
        }
    });

    c.add("river_join", "river_join", "join the two selected rivers whose ends meet into one (one undo entry)", |e, _| {
        let rivers = selected(e);
        let Some(d) = document(e) else { return no_tile() };
        let rivers = rivers.into_iter().filter(|&r| d.tile().tscene().type_of(r) == "SplineRiverInstance").collect::<Vec<_>>();
        let [a, b] = rivers[..] else { return fail("select two rivers") };
        match d.join_rivers(a, b) {
            Ok(()) => ok(""),
            Err(why) => fail(why),
        }
    });

    c.add(
        "river_ford",
        "river_ford <along m> <length m> | remove <i> | draw | list",
        "add a ford to the selected river, or take one away (one undo entry); draw: the next press on its water draws one; list: its fords",
        |e, a| {
            if a.first().is_some_and(|w| w == "draw") {
                return with_tile(e, |t, _| {
                    t.river_ui.drawing_ford = true;
                    ok("drawing a ford: press on the river and drag")
                });
            }

            let sel = primary(e);
            if a.first().is_some_and(|w| w == "list") {
                let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
                let fords = d.tile().tscene().get(r, "wce_fords").unwrap_or_default();
                return ok(if fords.is_empty() { "no fords".to_owned() } else { fords });
            }

            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            if a.first().is_some_and(|w| w == "remove") {
                let Some(i) = a.get(1).and_then(|v| v.parse::<usize>().ok()) else { return fail("usage: river_ford remove <i>") };
                d.remove_river_ford(r, i);
                return ok("");
            }

            let (Some(at), Some(l)) = (a.first().and_then(|v| number(v)), a.get(1).and_then(|v| number(v))) else {
                return fail("usage: river_ford <along m> <length m>");
            };
            d.add_river_ford(r, f64::from(at), f64::from(l));
            ok("")
        },
    );

    c.add(
        "river_cliff",
        "river_cliff <point|all> <none|left|right|both|outer|river> | list",
        "the selected river's point's (or all its points') own cliff banks (outer: the outer bank of its bend; river: as the river), one \
         undo entry; list: its cliff stretches (metres along it, the side)",
        |e, a| {
            use wce_tile_editor::tile_document::river_cliffs::cliff_mark;
            const USAGE: &str = "usage: river_cliff <point|all> <none|left|right|both|outer|river> | list";
            let sel = primary(e);
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            if a.first().is_some_and(|w| w == "list") {
                let cliffs = d.tile().river_cliffs(r);
                let text = cliffs.iter().map(|c| format!("{:.0}..{:.0} {}", c.from, c.to, cliff_mark(c.side))).collect::<Vec<_>>();
                return ok(if text.is_empty() { "no cliff banks".to_owned() } else { text.join("; ") });
            }

            let Some(points) = river_points(d, r, a.first()) else { return fail(USAGE) };
            match a.get(1).map(String::as_str) {
                Some("outer") => {
                    let marks = points.iter().map(|&p| cliff_mark(d.tile().river_outer_side(r, p))).collect::<Vec<_>>();
                    for mark in ["left", "right"] {
                        let of = points.iter().zip(&marks).filter(|(_, m)| **m == mark).map(|(p, _)| *p).collect::<Vec<_>>();
                        if !of.is_empty() {
                            d.set_river_cliff(r, &of, Some(mark));
                        }
                    }
                }

                Some("river") => {
                    d.set_river_cliff(r, &points, None);
                }

                Some(m) if d.set_river_cliff(r, &points, Some(m)) => {}
                _ => return fail(USAGE),
            }

            ok("")
        },
    );

    c.add(
        "river_cliffs",
        "river_cliffs none|outer|left|right|both",
        "the selected river's own cliff banks, where its points do not say (outer: the outer bank of its bends), one undo entry",
        |e, a| {
            let sel = primary(e);
            let (Some(d), Some(r), Some(m)) = (document(e), sel, a.first()) else {
                return fail("usage: river_cliffs none|outer|left|right|both");
            };
            if d.set_river_cliffs_mode(r, m) { ok("") } else { fail("usage: river_cliffs none|outer|left|right|both") }
        },
    );

    c.add(
        "river_bake",
        "river_bake [ask]",
        "bake the selected river (its shore, AI hints and reeds' exclusions made elements of their own in `<name> (autogen)`, the river \
         moved into a Don't Export layer), one undo entry; `ask`: open the Inspector's question instead",
        |e, a| {
            let Some(r) = primary(e) else { return fail("select a river") };
            if a.first().map(String::as_str) == Some("ask") {
                return with_tile(e, |t, _| {
                    t.bake_prompt = Some(r);
                    t.bake_prompt_open = true;
                    ok("asking")
                });
            }

            let Some(d) = document(e) else { return no_tile() };
            d.bake_river(r).map_or_else(fail, ok)
        },
    );

    c.add(
        "river_shore",
        "river_shore <point|all> <reeds|stones|decals|bed_decals|rapids> <none|few|some|thick|river>",
        "the selected river's point's (or all its points') own amount of a shore's reeds, stones, shore decals, bed decals or rapids \
         (river: as the river), one undo entry",
        |e, a| {
            use wce_tile_editor::tile_document::shores::{BED_DECALS_ATTR, DECALS_ATTR, RAPIDS_ATTR, REEDS_ATTR, STONES_ATTR};
            const USAGE: &str = "usage: river_shore <point|all> <reeds|stones|decals|bed_decals|rapids> <none|few|some|thick|river>";
            let sel = primary(e);
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            let Some(points) = river_points(d, r, a.first()) else { return fail(USAGE) };
            let attr = match a.get(1).map(String::as_str) {
                Some("reeds") => REEDS_ATTR,
                Some("stones") => STONES_ATTR,
                Some("decals") => DECALS_ATTR,
                Some("bed_decals") => BED_DECALS_ATTR,
                Some("rapids") => RAPIDS_ATTR,
                _ => return fail(USAGE),
            };
            let value = match a.get(2).map(String::as_str) {
                Some("river") => None,
                Some(v) if wce_tile::shores::amount(v).is_some() => Some(v),
                _ => return fail(USAGE),
            };
            if d.set_river_point_shore(r, &points, attr, value, "Point shore") { ok("") } else { fail(USAGE) }
        },
    );

    c.add(
        "river_shore_random",
        "river_shore_random <cliff runs %> <amount changes %> <seed> | reset | list",
        "the selected river's shore variation: its points' cliffs and amounts drawn by the seed (those set by hand kept), or taken away \
         (reset), one undo entry; list: each point's own shore values (* the variation's)",
        |e, a| {
            use wce_tile_editor::tile_document::river_point_shores::{POINT_SHORE_ATTRS, ShoreVariation};
            const USAGE: &str = "usage: river_shore_random <cliff runs %> <amount changes %> <seed> | reset | list";
            let sel = primary(e);
            let (Some(d), Some(r)) = (document(e), sel) else { return fail("select a river") };
            match a.first().map(String::as_str) {
                Some("reset") => match d.reset_river_shore(r) {
                    Ok(n) => ok(format!("{n} point(s) put back")),
                    Err(why) => fail(why),
                },
                Some("list") => {
                    let sc = d.tile().tscene();
                    let lines = sc
                        .polygon_points(r)
                        .iter()
                        .enumerate()
                        .map(|(i, &p)| {
                            let own = POINT_SHORE_ATTRS
                                .iter()
                                .filter_map(|a| sc.get(p, a).filter(|v| !v.trim().is_empty()).map(|v| format!("{a}={v}")))
                                .collect::<Vec<_>>();
                            let star = if d.tile().river_point_random(r, i) { "*" } else { "" };
                            format!("{i}{star}: {}", if own.is_empty() { "as the river".to_owned() } else { own.join(" ") })
                        })
                        .collect::<Vec<_>>();
                    ok(lines.join("\n"))
                }

                _ => {
                    let n = |i: usize| a.get(i).and_then(|v| v.parse::<f64>().ok());
                    let (Some(cliffs), Some(amounts), Some(seed)) = (n(0), n(1), a.get(2).and_then(|v| v.parse::<u64>().ok())) else {
                        return fail(USAGE);
                    };
                    match d.randomize_river_shore(r, ShoreVariation { cliffs, amounts, seed }) {
                        Ok(n) => ok(format!("{n} point(s) varied")),
                        Err(why) => fail(why),
                    }
                }
            }
        },
    );

    c.add(
        "water_planes",
        "water_planes",
        "log the tile's water planes: their model's bounds, place, scale and the world rectangle they cover",
        |e, _| {
            let Some(d) = document(e) else { return no_tile() };
            let t = d.tile();
            let sc = t.tscene();
            let lines = sc
                .find_all("SIMPLE_MESH_INSTANCE")
                .into_iter()
                .filter(|&p| sc.get(p, "key").is_some_and(|k| k.to_lowercase().contains("water_plane")))
                .map(|p| {
                    let m = t.model_of(p).map_or("no model yet".to_owned(), |m| format!("model {:?} .. {:?} ok {}", m.bmin, m.bmax, m.ok));
                    format!("{p}: {m}; position {:?} scale {:?}", t.world_position(p), sc.get(p, "scale"))
                })
                .collect::<Vec<_>>();
            ok(lines.join("\n"))
        },
    );

    c.add("river_snap", "river_snap", "snap the river ends at the edge onto their link target cells (one undo entry)", |e, _| {
        let Some(d) = document(e) else { return no_tile() };
        match d.snap_river_ends() {
            Ok(n) => ok(format!("{n} end(s) moved")),
            Err(why) => fail(why),
        }
    });

    c.add("spline_flip", "spline_flip", "reverse the selected river's or road's direction (one undo entry)", |e, _| {
        let sel = primary(e);
        let (Some(d), Some(sel)) = (document(e), sel) else { return fail("select a river or road") };
        match d.flip_spline(sel) {
            Ok(()) => ok(""),
            Err(why) => fail(why),
        }
    });

    c.add(
        "import_heights",
        "import_heights <picture> <black m> <white m> [add] [stored]",
        "a picture's brightness as the tile's heights over the whole height map, replacing them (or added); its top row the north \
         edge, as a map (stored: height_map_0.png's rows, from the south); one undo entry",
        |e, a| {
            let parsed = (a.len() >= 3).then(|| Some((number(&a[1])?, number(&a[2])?))).flatten();
            let (Some(d), Some((lo, hi))) = (document(e), parsed) else {
                return fail("usage: import_heights <picture> <black m> <white m> [add] [stored]");
            };
            let flag = |f: &str| a.iter().skip(3).any(|x| x == f);
            match d.import_height_map(Path::new(&a[0]), lo, hi, flag("add"), !flag("stored")) {
                Ok(n) => ok(format!("{n} samples changed")),
                Err(why) => fail(why),
            }
        },
    );

    c.add("stamp_height", "stamp_height <m>", "the stamp's height at its middle (negative: a hollow)", |e, a| {
        let Some(v) = a.first().and_then(|x| number(x)) else { return fail("usage: stamp_height <m>") };
        with_tile(e, |t, _| {
            t.brushes.brush.stamp_height_m = v;
            ok("")
        })
    });

    c.add("tint_freeform", "tint_freeform on|off", "the view filter that tints the freeform instances in the viewport", |e, a| {
        let Some(on) = a.first().and_then(|x| on_off(x)) else { return fail("usage: tint_freeform on|off") };
        let Some(d) = document(e) else { return no_tile() };
        d.tile_mut().display_mut().tint_freeform = on;
        ok("")
    });

    c.add("terrain_layer", "terrain_layer <height|blend|ground> list | add <name> | work <id|base> | show <id> on|off | opacity <id> <0..1> | up <id> | down <id> | merge <id> | remove <id> | depend <id> <scene layer path | none>",
        "the tile's terrain layers (the Tile panel's Terrain layers section)", |e, a| {
        let usage = "usage: terrain_layer <height|blend|ground> list | add <name> | work <id|base> | show <id> on|off | opacity <id> <0..1> | up <id> | down <id> | merge <id> | remove <id> | depend <id> <scene layer path | none>";
        let Some(kind) = a.first().and_then(|k| LayerType::named(k)) else { return fail(usage) };
        let Some(d) = document(e) else { return no_tile() };
        let id = a.get(2).and_then(|v| v.parse::<u64>().ok());
        let (rows, working) = d.terrain_layers(kind);
        match (a.get(1).map(String::as_str), id) {
            (Some("list"), _) => {}
            (Some("add"), _) => match d.add_terrain_layer(kind, a.get(2).map_or("Layer", String::as_str)) {
                Ok(id) => return ok(format!("layer {id}")),
                Err(why) => return fail(why),
            },

            (Some("work"), id) => d.set_working_layer(kind, id),
            (Some("show"), Some(id)) => {
                d.set_terrain_layer_visible(kind, id, a.get(3).is_some_and(|v| v == "on"));
            }

            (Some("opacity"), Some(id)) => {
                let Some(o) = a.get(3).and_then(|v| v.parse::<f32>().ok()) else { return fail(usage) };
                d.set_terrain_layer_opacity(kind, id, o);
                d.commit_terrain_layer("Layer opacity", kind);
            }

            (Some("up"), Some(id)) => d.move_terrain_layer(kind, id, 1),
            (Some("down"), Some(id)) => d.move_terrain_layer(kind, id, -1),
            (Some("merge"), Some(id)) => d.merge_terrain_layer(kind, id),
            (Some("depend"), Some(id)) => {
                let Some(path) = a.get(3) else { return fail(usage) };
                let layer = if path == "none" { None } else { match d.tile().find_layer(path) { Some(l) => Some(l), None => return fail("no such scene layer") } };
                d.set_terrain_layer_dependency(kind, id, layer);
            }

            (Some("remove"), Some(id)) => d.remove_terrain_layer(kind, id),
            _ => return fail(usage),
        }

        let (rows, working) = if a.get(1).is_some_and(|v| v == "list") { (rows, working) } else { document(e).map_or((vec![], None), |d| d.terrain_layers(kind)) };
        let list = rows.iter().map(|r| {
            let with = if r.depends.is_empty() { String::new() } else { format!(" with layer {}", r.depends) };
            format!("{} {}{} {:.2} {} KB{with}", r.id, r.name, if r.visible { "" } else { " (hidden)" }, r.opacity, r.bytes / 1024)
        }).collect::<Vec<_>>();
        ok(format!("working {}; {}", working.map_or("base".to_owned(), |w| w.to_string()), if list.is_empty() { "no layers".to_owned() } else { list.join("; ") }))
    });

    c.add(
        "road_items",
        "road_items",
        "how many instances stand along the roads (prefab parts and bridge pieces), and the bridges' pieces",
        |e, _| {
            let Some(d) = document(e) else { return no_tile() };
            ok(d.tile().road_items_report())
        },
    );

    c.add(
        "road_set",
        "road_set <attribute> <value>",
        "set an attribute of the selected procedural road (road_width, road_group ...: one undo entry)",
        |e, a| {
            let sel = primary(e);
            let (Some(sel), Some(attr), Some(value)) = (sel, a.first(), a.get(1)) else {
                return fail("select a road: road_set <attribute> <value>");
            };
            let Some(d) = document(e) else { return no_tile() };
            if d.set_attribute(sel, attr, value) { ok(format!("{attr} = {value}")) } else { fail(format!("{attr} did not change")) }
        },
    );

    c.add(
        "level_along",
        "level_along",
        "TEd's Spline Road: level the ground under the selected line to its height (one undo entry)",
        |e, _| {
            let sel = primary(e);
            with_tile(e, |t, e| {
                let Some(sel) = sel else { return fail("select a spline, polygon or line") };
                let Some(d) = document(e) else { return no_tile() };
                match d.level_along(sel, &t.brushes.brush) {
                    Ok(n) => ok(format!("{n} dabs")),
                    Err(why) => fail(why),
                }
            })
        },
    );

    c.add(
        "stroke_along",
        "stroke_along",
        "the active brush (tile_mode) stroked along the selected spline, polygon or line (one undo entry)",
        |e, _| {
            let sel = primary(e);
            with_tile(e, |t, e| {
                let (Some(sel), Some(kind)) = (sel, t.brush_kind()) else {
                    return fail("select a spline, polygon or line, with a brush mode active");
                };
                let Some(d) = document(e) else { return no_tile() };
                match d.stroke_along(kind, sel, &t.stroke_brush()) {
                    Ok(n) => ok(format!("{n} dabs")),
                    Err(why) => fail(why),
                }
            })
        },
    );

    c.add("falloff_window", "falloff_window on|off", "open or close the Brush falloff window", |e, a| {
        let Some(on) = a.first().and_then(|x| on_off(x)) else { return fail("usage: falloff_window on|off") };
        with_tile(e, |t, _| {
            t.brushes.falloff_open = on;
            ok("")
        })
    });

    c.add("paint_ground_type", "paint_ground_type <ground type | none> <x m> <z m> <steps> [open]", "a ground types stroke at a point of the tile with the brush's radius (one undo entry; a name with spaces in quotes); open: the stroke goes on, the next call without it ends it", |e, a| {
        with_doc(e, |t, e| {
            let parsed = (a.len() >= 4).then(|| Some((number(&a[1])?, number(&a[2])?, number(&a[3])?))).flatten();
            let ground = a.first().and_then(|n| if n == "none" { Some(GROUND_ERASE) } else { GROUND_TYPES.iter().position(|(g, _)| g == n).map(|i| i as u8) });
            let (Some((x, z, n)), Some(ground)) = (parsed, ground) else { return fail("usage: paint_ground_type <ground type | none> <x m> <z m> <steps>") };
            let d = document(e).expect("a tile");
            for _ in 0..n as i32 {
                d.brush_step(BrushKind::Ground(ground), x, z, t.brushes.brush.clone(), 1.0 / 60.0);
            }

            if a.get(4).is_none_or(|w| w != "open") {
                d.end_stroke();
            }

            if d.tile().ground_rgb_at(x, z).is_none() { fail("no ground type map there") } else { ok("") }
        })
    });

    c.add(
        "texture_group",
        "texture_group <0..3> <name>",
        "set one of the tile entry's four texture groups (red, green, blue, alpha; one undo entry)",
        |e, a| {
            let parsed = (a.len() >= 2).then(|| number(&a[0])).flatten();
            let (Some(d), Some(slot)) = (document(e), parsed) else { return fail("usage: texture_group <0..3> <name>") };
            if !d.texture_group_names().contains(&a[1]) {
                return fail(format!("no texture group '{}' in the climates", a[1]));
            }

            match d.set_texture_group(slot as usize, &a[1]) {
                Ok(()) => ok(""),
                Err(m) => fail(m),
            }
        },
    );

    c.add(
        "veg_brush",
        "veg_brush on|off [radius m] [spacing m] [clearance m] [fill 0..1]",
        "the vegetation brush: paint trees instead of placing one per click, and its settings",
        |e, a| {
            let on = match a.first().map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return fail("usage: veg_brush on|off [radius m] [spacing m] [clearance m] [fill 0..1]"),
            };

            with_tile(e, |t, e| {
                let mut b = t.veg_brush(e);
                b.on = on;
                let num = |i: usize| a.get(i).and_then(|v| number(v));
                b.radius = num(1).unwrap_or(b.radius);
                b.spacing = num(2).unwrap_or(b.spacing);
                b.clearance = num(3).unwrap_or(b.clearance);
                b.fill = num(4).unwrap_or(b.fill);
                t.set_veg_brush(e, b);
                ok("")
            })
        },
    );

    c.add(
        "veg_set_new",
        "veg_set_new <name>",
        "a new vegetation set from the selected trees, or buildings (each kind weighted by how many there are)",
        |e, a| {
            let Some(name) = a.first().cloned() else { return fail("usage: veg_set_new <name>") };
            with_tile(e, |t, e| t.new_vegetation_set(e, &name).map_or_else(fail, ok))
        },
    );

    c.add(
        "veg_set_add",
        "veg_set_add <key>...",
        "add trees (or buildings) to the new set (not saved) and place or paint with it, as Ctrl + click on them in the Create panel does",
        |e, a| {
            if a.is_empty() {
                return fail("usage: veg_set_add <key>...");
            }

            let keys =
                a.iter().map(|k| wce_tile::vegetation_sets::SetEntry { key: k.clone(), weight: 1.0, scale: None }).collect::<Vec<_>>();
            with_tile(e, |t, e| {
                let trees = t.catalogue(e, "VEGETATION_INSTANCE");
                let buildings = t.catalogue(e, "BUILDING_INSTANCE");
                let kind = if keys.iter().all(|k| trees.contains(&k.key)) {
                    wce_tile::vegetation_sets::SetKind::Vegetation
                } else if keys.iter().all(|k| buildings.contains(&k.key)) {
                    wce_tile::vegetation_sets::SetKind::Building
                } else {
                    return fail("the keys are not all trees or all buildings of the game's files");
                };

                t.add_to_new_set(e, kind, &keys);
                ok(t.status.clone())
            })
        },
    );

    c.add(
        "biome_area",
        "biome_area <biome> <x m> <z m> <x m> <z m> <x m> <z m>...",
        "an area of a biome (a preset's or a built-in one's name; quoted when it has spaces) drawn through ground points: the tile takes the biome in, the area is a vegetation exclusion polygon with wce_biome",
        |e, a| {
            let Some(name) = a.first().cloned() else { return fail("usage: biome_area <biome> <x> <z> ...") };
            let pts = a[1..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
            if pts.len() < 3 {
                return fail("an area needs 3 points at least");
            }

            with_tile(e, |t, e| {
                let Some(b) = t.biome_presets(e).iter().find(|b| b.name == name).cloned() else { return fail(format!("no biome {name}")) };
                let Some(d) = document(e) else { return no_tile() };
                let Some(into) = t.new_items_layer(d) else { return fail("no layer") };
                d.adopt_biome(&b);
                let line = wce_tile_editor::tile_document::Create::Line(
                    pts.iter().map(|&(x, z)| Float3::new(x, d.tile().terrain_height(x, z), z)).collect(),
                );
                let attrs = std::collections::BTreeMap::from([
                    (wce_tile::biomes::BIOME_ATTR.to_owned(), b.name.clone()),
                    (wce_tile::biomes::SEED_ATTR.to_owned(), "1".to_owned()),
                    ("name".to_owned(), b.name.clone()),
                ]);
                d.create_with(wce_tile::biomes::AREA_TYPE, into, &line, "", &attrs)
                    .map_or_else(fail, |elem| ok(format!("biome area {elem} of {}", b.name)))
            })
        },
    );

    c.add(
        "height_patch",
        "height_patch <shape> <height m> <x m> <z m> <x m> <z m> <x m> <z m>...",
        "a height patch (dome, plateau, ridge, escarpment or basin; docs/tools/tile/tile_generator.md) over a closed outline through \
         ground points, rising (a basin: sinking) that many metres; it owns a height layer made again as it changes",
        |e, a| {
            const USAGE: &str = "usage: height_patch <shape> <height m> <x> <z> <x> <z> <x> <z>...";
            let (Some(shape), Some(height)) =
                (a.first().and_then(|s| wce_tile::height_patch::Shape::named(s)), a.get(1).and_then(|v| number(v)))
            else {
                return fail(USAGE);
            };
            let pts = a[2..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
            if pts.len() < 3 {
                return fail("a height patch needs 3 points at least");
            }

            with_tile(e, |t, e| {
                let Some(d) = document(e) else { return no_tile() };
                let Some(into) = t.new_items_layer(d) else { return fail("no layer") };
                let line = wce_tile_editor::tile_document::Create::Line(
                    pts.iter().map(|&(x, z)| Float3::new(x, d.tile().terrain_height(x, z), z)).collect(),
                );
                let attrs = std::collections::BTreeMap::from([
                    ("patch_shape".to_owned(), shape.name().to_owned()),
                    ("patch_height".to_owned(), wce_tile::ted_scene::format_number(f64::from(height))),
                ]);
                d.create_with(wce_tile::new_instances::HEIGHT_PATCH, into, &line, "", &attrs)
                    .map_or_else(fail, |elem| ok(format!("height patch {elem} ({})", shape.name())))
            })
        },
    );

    c.add(
        "height_patch_set",
        "height_patch_set <shape|height|rim|rim_width|facing|roughness|seed> <value>",
        "set a setting of the selected height patch (one undo entry; its layer follows)",
        |e, a| {
            let (Some(attr), Some(value)) = (a.first(), a.get(1)) else {
                return fail("usage: height_patch_set <shape|height|rim|rim_width|facing|roughness|seed> <value>");
            };
            let sel = primary(e);
            let (Some(d), Some(p)) = (document(e), sel) else { return fail("select a height patch") };
            if !d.tile().is_height_patch(p) {
                return fail("select a height patch");
            }

            if d.set_attribute(p, &format!("patch_{attr}"), value) { ok("") } else { fail("unchanged") }
        },
    );

    c.add(
        "height_patches",
        "height_patches",
        "list the height patches' layers: their names and owners (finishing what is being made first)",
        |e, _| {
            let Some(d) = document(e) else { return no_tile() };
            d.refresh_terrain();
            let layers = d.project().layers.as_ref().and_then(|l| l.height.as_ref());
            let rows = layers
                .map(|s| {
                    s.layers
                        .iter()
                        .filter(|l| wce_tile_editor::tile_document::height_patches::is_patch_owner(&l.owner))
                        .map(|l| format!("{} [{}]", l.name, l.owner))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            ok(format!("{} height patch layer(s): {}", rows.len(), rows.join("; ")))
        },
    );

    c.add(
        "area_brush",
        "area_brush <paint|points> | area_brush reshape <on|off> | area_brush <add|erase> <radius m> <x m> <z m> [<x m> <z m>]...",
        "the area brush: paint|points: closed shapes drawn are painted or clicked point by point; reshape: paint the selected \
         polygon's shape; add|erase: one stroke through the points",
        |e, a| {
            let usage =
                "usage: area_brush <paint|points> | area_brush reshape <on|off> | area_brush <add|erase> <radius m> <x m> <z m> ...";
            match a.first().map(String::as_str) {
                Some("paint" | "points") => with_tile(e, |t, _| {
                    t.set_area_paint(a[0] == "paint");
                    ok(format!("closed shapes: {}", if t.area_brush.paint { "painted" } else { "points clicked" }))
                }),
                Some("reshape") => with_tile(e, |t, _| {
                    t.area_brush.reshape = a.get(1).is_some_and(|v| v == "on");
                    ok(format!("paint its shape: {}", t.area_brush.reshape))
                }),
                Some(what @ ("add" | "erase")) => {
                    let erase = what == "erase";
                    let Some(radius) = a.get(1).and_then(|v| number(v)) else { return fail(usage) };
                    let pts = a[2..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
                    if pts.is_empty() {
                        return fail(usage);
                    }

                    with_tile(e, |t, e| {
                        if !t.area_painting(e) {
                            return fail(
                                "nothing to paint: draw a closed shape with area_brush paint, or select one with area_brush reshape on",
                            );
                        }

                        t.area_brush.radius = radius;
                        for (k, &(x, z)) in pts.iter().enumerate() {
                            t.cursor = Float3::new(x, 0.0, z);
                            if k == 0 {
                                t.begin_area_stroke(e, erase);
                            } else {
                                t.area_dab(e);
                            }
                        }

                        if t.area_brush.stroke.is_none() {
                            return fail(t.status.clone());
                        }

                        t.gesture = None;
                        t.end_area_stroke(e).map_or_else(fail, ok)
                    })
                }

                _ => fail(usage),
            }
        },
    );

    c.add(
        "lake_cliff_brush",
        "lake_cliff_brush <on|off> | <add|erase> <radius m> <x m> <z m> [<x m> <z m>]...",
        "the selected lake's cliff brush on or off; or one stroke of it through ground points (the tool's stroke: add makes its shore a \
         cliff bank under the brush, erase takes it off)",
        |e, a| {
            let usage = "usage: lake_cliff_brush <on|off> | lake_cliff_brush <add|erase> <radius m> <x m> <z m> ...";
            match a.first().map(String::as_str) {
                Some(w @ ("on" | "off")) => {
                    let on = w == "on";
                    with_tile(e, |t, _| {
                        t.area_brush.cliffs = on;
                        ok(format!("lake cliff brush {w}"))
                    })
                }
                Some(what @ ("add" | "erase")) => {
                    let erase = what == "erase";
                    let Some(radius) = a.get(1).and_then(|v| number(v)) else { return fail(usage) };
                    let pts = a[2..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
                    if pts.is_empty() {
                        return fail(usage);
                    }

                    with_tile(e, |t, e| {
                        t.area_brush.cliffs = true;
                        if t.cliff_lake(e).is_none() {
                            return fail("select a lake (alone) first");
                        }

                        t.area_brush.radius = radius;
                        for (k, &(x, z)) in pts.iter().enumerate() {
                            t.cursor.x = x;
                            t.cursor.z = z;
                            if k == 0 {
                                t.begin_area_stroke(e, erase);
                            } else {
                                t.area_dab(e);
                            }
                        }

                        t.gesture = None;
                        match t.end_area_stroke(e) {
                            Ok(m) => ok(m),
                            Err(m) => fail(m),
                        }
                    })
                }
                _ => fail(usage),
            }
        },
    );

    c.add(
        "biome_brush",
        "biome_brush <add|erase> <biome|-> <radius m> <x m> <z m> [<x m> <z m>]... | soft <softness 0-1> [strength 0-1] | \
         held <add|erase> <radius m> <x m> <z m>... | move <x m> <z m>... | release | cancel",
        "one stroke of the biome brush through ground points: add grows the area under the first point (else makes one of the biome), \
         erase takes from it; soft: how much of the brush is falloff, and how fast it paints; held: the Biomes window's stroke, left open, \
         painting for as long as frames go by, move going on with it, release ending it, cancel giving it up",
        |e, a| {
            let usage = "usage: biome_brush <add|erase> <biome|-> <radius m> <x m> <z m> ... | biome_brush held <add|erase> <radius m> <x m> <z m> ...";

            match a.first().map(String::as_str) {
                Some("soft") => {
                    let (Some(softness), strength) = (a.get(1).and_then(|v| number(v)), a.get(2).and_then(|v| number(v))) else {
                        return fail(usage);
                    };
                    return with_tile(e, |t, _| {
                        t.area_brush.softness = softness.clamp(0.0, 1.0);
                        t.area_brush.strength = strength.unwrap_or(t.area_brush.strength).clamp(0.05, 1.0);
                        ok(format!("biome brush: softness {}, strength {}", t.area_brush.softness, t.area_brush.strength))
                    });
                }

                Some("move") => {
                    let pts = a[1..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
                    return with_tile(e, |t, e| {
                        if !t.biome_stroke_held() {
                            return fail("no stroke is held");
                        }

                        for &(x, z) in &pts {
                            (t.cursor.x, t.cursor.z) = (x, z);
                            t.area_dab(e);
                        }

                        ok(format!("biome brush: a stroke held ({})", t.area_stroke_state()))
                    });
                }

                Some(how @ ("release" | "cancel")) => {
                    let end = if how == "release" { crate::gesture::End::Confirm } else { crate::gesture::End::Cancel };
                    return with_tile(e, |t, e| {
                        t.end_gesture(e, end);
                        ok(t.status.clone())
                    });
                }

                _ => {}
            }

            // The tool's own stroke through the points, left open (as while the mouse is held): what it shows on the way.
            if a.first().is_some_and(|w| w == "held") {
                let (Some(what), Some(radius)) = (a.get(1).cloned(), a.get(2).and_then(|v| number(v))) else { return fail(usage) };
                let pts = a[3..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
                if pts.is_empty() {
                    return fail(usage);
                }

                return with_tile(e, |t, e| {
                    t.open_biomes();
                    if !t.painting_draft() {
                        t.start_biome_area(e, true);
                    }

                    t.area_brush.radius = radius;
                    for (k, &(x, z)) in pts.iter().enumerate() {
                        t.cursor.x = x;
                        t.cursor.z = z;
                        if k == 0 {
                            t.begin_area_stroke(e, what == "erase");
                        } else {
                            t.area_dab(e);
                        }
                    }

                    ok(format!("biome brush: a stroke held ({})", t.area_stroke_state()))
                });
            }

            let (Some(what), Some(name), Some(radius)) = (a.first().cloned(), a.get(1).cloned(), a.get(2).and_then(|v| number(v))) else {
                return fail(usage);
            };
            let dabs = a[3..].chunks(2).filter_map(|p| Some((number(p.first()?)?, number(p.get(1)?)?))).collect::<Vec<_>>();
            if dabs.is_empty() || !matches!(what.as_str(), "add" | "erase") {
                return fail(usage);
            }

            with_tile(e, |t, e| {
                let biome = if name == "-" { None } else { t.biome_presets(e).iter().find(|b| b.name == name).cloned() };
                t.area_brush.radius = radius;
                let brush = t.biome_brush(what == "erase");
                let Some(d) = document(e) else { return no_tile() };
                let Some(into) = t.new_items_layer(d) else { return fail("no layer") };
                let at = dabs[0];
                let area = d.tile().biome_areas().into_iter().find(|x| wce_tile::biomes::inside(&x.points, at.0, at.1)).map(|x| x.elem);
                let biome_name = match (&biome, area) {
                    (Some(b), None) => {
                        d.adopt_biome(b);
                        b.name.clone()
                    }

                    (_, Some(_)) => String::new(),
                    (None, None) => return fail("no area under the first point, and no biome to make one of"),
                };
                d.biome_stroke(area, into, &biome_name, &dabs, &brush)
                    .map_or_else(fail, |areas| ok(format!("biome brush: {} area(s) after the stroke", areas.len())))
            })
        },
    );

    c.add(
        "biome_soften",
        "biome_soften [<x m> <z m>]",
        "the biome area selected, or under a ground point, drawn as a polygon: made to thin out past its outline, as a painted one",
        |e, a| on_biome_area(e, a, TileTool::soften_biome_area),
    );

    c.add(
        "biome_objects",
        "biome_objects [<x m> <z m>]",
        "the trees, plants and rocks of the biome area selected, or under a ground point, made objects of the tile in a new layer",
        |e, a| on_biome_area(e, a, TileTool::biome_area_to_objects),
    );

    c.add("biomes_wait", "biomes_wait", "the biome areas' contents made now: how many areas, trees and plants, rocks", |e, _| {
        let Some(d) = document(e) else { return no_tile() };
        d.finish_biomes();
        let (trees, rocks) = d.tile().biome_item_counts();
        ok(format!("{} biome area(s): {trees} tree(s) and plant(s), {rocks} rock(s)", d.tile().biome_areas().len()))
    });

    c.add(
        "biomes",
        "biomes window [simple | advanced] [preset] | pick <Trees | Undergrowth | Rocks> [search]",
        "the biomes' window open, showing the plain choices or every number (and a preset, by name); pick: a row's key picker open (with a \
         search)",
        |e, a| match (a.first().map(String::as_str), a.get(1).map(String::as_str)) {
            (Some("window"), mode) => {
                let (mode, rest) = match mode {
                    Some(m @ ("simple" | "advanced")) => (Some(m == "advanced"), a.get(2..).unwrap_or_default()),
                    _ => (None, a.get(1..).unwrap_or_default()),
                };
                let name = rest.join(" ");
                with_tile(e, |t, e| {
                    let preset = t.biome_presets(e).iter().find(|b| b.name == name).cloned();
                    if !name.is_empty() && preset.is_none() {
                        return fail(format!("no biome {name}"));
                    }

                    t.open_biomes();
                    if let Some(m) = mode {
                        t.biomes.advanced = m;
                    }

                    if let Some(b) = preset {
                        t.biomes.draft = Some(b);
                    }

                    ok("biomes' window open")
                })
            }
            (Some("pick"), Some(row)) => {
                let (row, search) = (row.to_owned(), a.get(2).cloned().unwrap_or_default());
                with_tile(e, |t, _| {
                    t.open_biomes();
                    t.key_picker.open_request = Some((row, search));
                    ok("biomes' key picker asked for")
                })
            }
            (Some("set"), Some(field)) => {
                let field = field.to_owned();
                let value = a.get(2..).unwrap_or_default().join(" ");
                with_tile(e, |t, e| {
                    let mut b = t.biome_draft(e);
                    if let Some(p) = crate::biomes_panel::props_field(&mut b, &field) {
                        *p = wce_tile::biomes::Props::parse(&value);
                    } else if let Some(slot) = crate::biomes_panel::number_field(&mut b, &field) {
                        let Some(v) = number(&value) else { return fail("usage: biomes set <field> <value>") };
                        *slot = v;
                    } else if let Some(slot) = crate::biomes_panel::switch_field(&mut b, &field) {
                        *slot = match value.as_str() {
                            "1" => true,
                            "0" => false,
                            _ => return fail(format!("usage: biomes set {field} <0 | 1>")),
                        };
                    } else if let Some(slot) = crate::biomes_panel::range_field(&mut b, &field) {
                        let ends = value.split_whitespace().map(number).collect::<Option<Vec<f32>>>();
                        let Some(&[lo, hi]) = ends.as_deref() else {
                            return fail(format!("usage: biomes set {field} <smallest> <largest>"));
                        };
                        *slot = (lo, hi);
                    } else {
                        return fail(format!("no biome field {field}"));
                    }

                    t.biome_draft_edited(b);
                    t.give_tile_edited_biome(e);
                    ok(format!("biome draft: {field} {value}"))
                })
            }
            _ => fail(
                "usage: biomes window [simple | advanced] [preset] | pick <Trees | Undergrowth | Rocks> [search] | set <field> <value>",
            ),
        },
    );

    c.add(
        "texture_rules",
        "texture_rules <off | load <preset> | file <path> | window [simple | advanced] | outline <on | off> [rule] | area <rule> | wait>",
        "the tile's texture rules: off (with their layer), a preset's or a file's rules, the window; area: how much a rule (from 1) \
         covers alone; wait: make the layer now",
        |e, a| {
            let usage = "usage: texture_rules <off | load <preset> | file <path> | window [simple | advanced] | outline <on | off> [rule] | area <rule> | wait>";
            match (a.first().map(String::as_str), a.get(1)) {
                (Some("off"), None) => {
                    let Some(d) = document(e) else { return no_tile() };
                    d.set_texture_rules(None);
                    ok("texture rules off")
                }

                (Some("load"), Some(name)) => with_tile(e, |t, e| t.load_rules_preset(e, name).map_or_else(fail, ok)),
                (Some("file"), Some(path)) => {
                    let set = match std::fs::read(path).map_err(|err| err.to_string()).and_then(|b| wce_tile::texture_rules::parse(&b)) {
                        Ok(set) => set,
                        Err(err) => return fail(format!("{path}: {err}")),
                    };
                    let Some(d) = document(e) else { return no_tile() };
                    let n = set.rules.len();
                    d.set_texture_rules(Some(set));
                    ok(format!("texture rules: {n} from {path}"))
                }

                (Some("window"), mode) if mode.is_none_or(|m| m == "simple" || m == "advanced") => with_tile(e, |t, _| {
                    t.open_texture_rules();
                    if let Some(m) = mode {
                        t.rules_ui.advanced = m == "advanced";
                    }

                    ok("texture rules' window open")
                }),

                (Some("outline"), Some(v)) if v == "on" || v == "off" => {
                    let rule = a.get(2).and_then(|n| n.parse::<usize>().ok()).and_then(|n| n.checked_sub(1));
                    with_tile(e, |t, _| {
                        t.rules_ui.show_area = v == "on";
                        if let Some(i) = rule {
                            t.rules_ui.selected = i;
                        }

                        ok(format!("texture rules' outline {v}"))
                    })
                }

                (Some("area"), Some(n)) => {
                    let Some(i) = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else { return fail(usage) };
                    let Some(d) = document(e) else { return no_tile() };
                    let Some(rules) = d.texture_rules().map(|r| r.rules.clone()) else { return fail("the tile has no texture rules") };
                    match d.texture_rule_area(&rules, i, 2.0) {
                        Ok(area) => {
                            let on = area.weights.iter().filter(|&&w| w >= 0.5).count();
                            let mean = area.weights.iter().map(|&w| f64::from(w)).sum::<f64>() / area.weights.len().max(1) as f64;
                            ok(format!(
                                "rule {} '{}': {:.1} % of the tile (without its border) at least half, mean weight {mean:.3}",
                                i + 1,
                                rules[i].name,
                                100.0 * on as f64 / area.weights.len().max(1) as f64
                            ))
                        }

                        Err(err) => fail(err),
                    }
                }

                (Some("wait"), None) => {
                    let Some(d) = document(e) else { return no_tile() };
                    d.finish_texture_rules();
                    let missing = d.texture_rules_missing_groups();
                    let p = d.project();
                    let mut msg = format!(
                        "{} (the tile {:.0} x {:.0} m, its border {:.0} m)",
                        d.texture_rules_summary().unwrap_or_else(|| "no texture rules' layer".to_owned()),
                        p.extent_x(),
                        p.extent_z(),
                        p.border_m()
                    );
                    use wce_tile_editor::tile_document::texture_rules::Remade;
                    match d.texture_rules_last_part() {
                        Some(Remade::Part(r)) => msg.push_str(&format!("; remade {} x {} pixels of it", r[2] - r[0], r[3] - r[1])),
                        Some(Remade::Nothing) => msg.push_str("; nothing to remake"),
                        Some(Remade::Whole) => msg.push_str("; remade whole"),
                        None => {}
                    }

                    if !missing.is_empty() {
                        msg += &format!("; not in this tile: {}", missing.join(", "));
                    }

                    ok(msg)
                }

                _ => fail(usage),
            }
        },
    );

    c.add(
        "veg_paint",
        "veg_paint <x m> <z m> [<x m> <z m>]...",
        "one stroke of the vegetation brush through ground points (a dab at each): its trees go into the working layer",
        |e, a| {
            let pts = a.chunks(2).map(|p| (p.first().and_then(|v| number(v)), p.get(1).and_then(|v| number(v)))).collect::<Vec<_>>();
            if pts.is_empty() || a.len() % 2 != 0 || pts.iter().any(|p| p.0.is_none() || p.1.is_none()) {
                return fail("usage: veg_paint <x m> <z m> [<x m> <z m>]...");
            }

            with_tile(e, |t, e| {
                if !t.painting_trees(e) {
                    return fail("not painting trees (start placing a tree with the brush on)");
                }

                for (i, (x, z)) in pts.iter().map(|p| (p.0.unwrap_or_default(), p.1.unwrap_or_default())).enumerate() {
                    let Some(d) = document(e) else { return no_tile() };
                    t.cursor = Float3::new(x, d.tile().terrain_height(x, z), z);
                    if i == 0 {
                        t.begin_stroke(e, false);
                    } else {
                        t.dab(e);
                    }
                }

                ok(t.end_stroke_veg(e))
            })
        },
    );

    c.add(
        "veg_erase",
        "veg_erase <x m> <z m>",
        "the vegetation brush's taking away (Ctrl + drag) once at a ground point: the manual trees in its circle go",
        |e, a| {
            let (Some(x), Some(z)) = (a.first().and_then(|v| number(v)), a.get(1).and_then(|v| number(v))) else {
                return fail("usage: veg_erase <x m> <z m>");
            };
            with_tile(e, |t, e| {
                let Some(d) = document(e) else { return no_tile() };
                t.cursor = Float3::new(x, d.tile().terrain_height(x, z), z);
                t.begin_stroke(e, true);
                ok(t.end_stroke_veg(e))
            })
        },
    );

    c.add(
        "mark_height",
        "mark_height <name> <x m> <z m>",
        "remember the terrain height at a point under a name (for assert_height_delta)",
        |e, a| {
            with_doc(e, |t, e| {
                let parsed = (a.len() >= 3).then(|| Some((number(&a[1])?, number(&a[2])?))).flatten();
                let Some((x, z)) = parsed else { return fail("usage: mark_height <name> <x m> <z m>") };
                let h = document(e).expect("a tile").tile().terrain_height(x, z);
                t.marks.insert(a[0].clone(), h);
                ok("")
            })
        },
    );

    c.add(
        "assert_height_delta",
        "assert_height_delta <name> <x m> <z m> <min> <max>",
        "test: the height at a point changed by an amount in [min, max] since mark_height",
        |e, a| {
            with_doc(e, |t, e| {
                let parsed = (a.len() >= 5).then(|| Some((number(&a[1])?, number(&a[2])?, number(&a[3])?, number(&a[4])?))).flatten();
                let Some((x, z, lo, hi)) = parsed else { return fail("usage: assert_height_delta <name> <x m> <z m> <min> <max>") };
                let Some(&mark) = t.marks.get(&a[0]) else { return fail(format!("no mark '{}'", a[0])) };
                let delta = document(e).expect("a tile").tile().terrain_height(x, z) - mark;
                if delta >= lo && delta <= hi { ok("") } else { fail(format!("height changed by {delta:.4}, expected {lo:.4} .. {hi:.4}")) }
            })
        },
    );

    c.add("assert_height", "assert_height <x m> <z m> <height m> [tolerance]", "test: the terrain height at a point", |e, a| {
        let parsed = (a.len() >= 3).then(|| Some((number(&a[0])?, number(&a[1])?, number(&a[2])?))).flatten();
        let (Some(d), Some((x, z, h))) = (document(e), parsed) else {
            return fail("usage: assert_height <x m> <z m> <height m> [tolerance]");
        };
        let tol = a.get(3).and_then(|v| number(v)).unwrap_or(0.01);
        let got = d.tile().terrain_height(x, z);
        if (got - h).abs() <= tol { ok("") } else { fail(format!("height {got:.4}, expected {h:.4}")) }
    });

    c.add(
        "assert_blend",
        "assert_blend <x m> <z m> <group 0..3> <variation 0..3> <min weight 0..65535> [max weight]",
        "test: a blend map weight at a point",
        |e, a| {
            let parsed =
                (a.len() >= 5).then(|| Some((number(&a[0])?, number(&a[1])?, number(&a[2])?, number(&a[3])?, number(&a[4])?))).flatten();
            let (Some(d), Some((x, z, g, v, lo))) = (document(e), parsed) else {
                return fail("usage: assert_blend <x m> <z m> <group> <variation> <min weight> [max weight]");
            };
            let hi = a.get(5).and_then(|v| number(v)).unwrap_or(65535.0);
            if let Err(why) = d.tile_mut().load_blend() {
                return fail(why);
            }

            let Some(p) = d.tile().blend_pixel_at(x, z) else { return fail("no blend map read there") };
            let got = f32::from(p[(g as usize).min(3) * 4 + (v as usize).min(3)]);
            if (lo..=hi).contains(&got) { ok("") } else { fail(format!("weight {got}, expected {lo} .. {hi}")) }
        },
    );

    c.add(
        "assert_ground_type",
        "assert_ground_type <x m> <z m> <ground type | none>",
        "test: the ground type painted at a point",
        |e, a| {
            let parsed = (a.len() >= 3).then(|| Some((number(&a[0])?, number(&a[1])?))).flatten();
            let (Some(d), Some((x, z))) = (document(e), parsed) else {
                return fail("usage: assert_ground_type <x m> <z m> <ground type | none>");
            };
            if let Err(why) = d.tile_mut().load_ground() {
                return fail(why);
            }

            let Some(rgb) = d.tile().ground_rgb_at(x, z) else { return fail("no ground type map there") };
            let got = GROUND_TYPES.iter().find(|(_, c)| *c == rgb).map_or(if rgb == [0, 0, 0] { "none" } else { "?" }, |(n, _)| *n);
            if got == a[2] { ok("") } else { fail(format!("ground type {got} ({rgb:?})")) }
        },
    );
}

/// A river's points a script names: `all`, or one by its index; none for anything else.
fn river_points(d: &wce_tile_editor::tile_document::TileDocument, river: usize, which: Option<&String>) -> Option<Vec<usize>> {
    let n = d.tile().tscene().polygon_points(river).len();
    match which.map(String::as_str) {
        Some("all") => Some((0..n).collect()),
        Some(v) => v.parse::<usize>().ok().filter(|&i| i < n).map(|i| vec![i]),
        None => None,
    }
}
