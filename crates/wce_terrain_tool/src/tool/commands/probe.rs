//! What is at a place of the shown map: the ground, the far material, the tiles.

use super::*;

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_ray",
        "terrain_ray <x> <y> [width height] [bed]",
        "the Terrain tool: what the camera's ray through a pixel of an image of that size (default 1920 x 1080) meets first, the drawn \
         ground (the LF and the tiles' own heights) or the sea (with `bed`: through the sea to its bed): its map cell and height \
         (metres)",
        |e, a| {
            let bed = a.last().is_some_and(|x| x == "bed");
            let v: Vec<f32> = a.iter().filter_map(|x| x.parse().ok()).collect();
            if v.len() != 2 && v.len() != 4 {
                return CommandResult::fail("usage: terrain_ray <x> <y> [width height] [bed]");
            }
            let (w, h) = if v.len() == 4 { (v[2], v[3]) } else { (1920.0, 1080.0) };
            let (o, d) = e.viewport.camera().ray(2.0 * (v[0] + 0.5) / w - 1.0, 1.0 - 2.0 * (v[1] + 0.5) / h, w / h);
            with_terrain(e, |t, _| {
                let (Some(s), Some(frame)) = (t.view.streamer.as_ref(), t.view.frame()) else {
                    return CommandResult::fail("no map shown");
                };
                let m = |y: f32| (f64::from(y) - f64::from(frame.sea_y())) * frame.unit;
                let mut k = 0.0f32;
                while k < 2.0e6 {
                    let q = o + d * k;
                    let ground = s.ground_at(&frame, f64::from(q.x), f64::from(q.z));
                    let (cx, cy) = frame.cell_of(f64::from(q.x), f64::from(q.z));
                    if q.y <= if bed { ground } else { ground.max(frame.sea_y()) } {
                        let what = if ground >= frame.sea_y() { "ground" } else { "sea" };
                        return CommandResult::success(format!(
                            "{what} at cell {cx:.2}, {cy:.2}: ground {:.1} m, ray {:.1} m",
                            m(ground),
                            m(q.y)
                        ));
                    }
                    k += 2.0;
                }
                CommandResult::fail("the ray meets nothing")
            })
        },
    );

    c.add(
        "terrain_far_relief",
        "terrain_far_relief <x> <y> [x1 y1 steps]",
        "the Terrain tool: a campaign map's far material's relief (the tiles' own heights over the LF, metres) at a map cell point, or \
         along a line of them",
        |e, a| {
            let v: Vec<f64> = a.iter().filter_map(|x| x.parse().ok()).collect();
            if v.len() != 2 && v.len() != 5 {
                return CommandResult::fail("usage: terrain_far_relief <x> <y> [x1 y1 steps]");
            }
            with_terrain(e, |t, e| {
                let (Some(s), Some(frame)) = (t.view.streamer.as_ref(), t.view.frame()) else {
                    return CommandResult::fail("no map shown");
                };
                let Some(far) = s.far_map() else { return CommandResult::fail("no far material yet") };
                let (w, h) = (frame.map.width, frame.map.height);
                let steps = if v.len() == 5 { v[4].max(1.0) as usize } else { 0 };
                let (x1, y1) = if steps > 0 { (v[2], v[3]) } else { (v[0], v[1]) };
                let mut out = vec![];
                for k in 0..=steps {
                    let f = if steps == 0 { 0.0 } else { k as f64 / steps as f64 };
                    let (x, y) = (v[0] + (x1 - v[0]) * f, v[1] + (y1 - v[1]) * f);
                    let metres = f64::from(far.relief_at(x, y, w, h)) * frame.unit;
                    out.push(format!("({x:.1}, {y:.1}) {metres:.1}"));
                }
                // At one point, the placements over it: their tile, size, turn, flip and the point in their own frame.
                if steps == 0 {
                    // The LFs there (metres; the sea's level 0).
                    let (fx, fz) = frame.from_map.apply(v[0], v[1]);
                    let m = |y: f32| (f64::from(y) - f64::from(frame.sea_y())) * frame.unit;
                    let sea = frame.sea_lf.as_ref().map(|s| m(s.height_at(fx as f32, fz as f32)));
                    let cliff = |i: usize| frame.map.placements[i].location.to_ascii_lowercase().contains("cliff");
                    out.push(frame.cell_note(v[0].floor() as i32, v[1].floor() as i32, &cliff));
                    out.push(frame.plain_note(v[0].floor() as i32, v[1].floor() as i32));
                    out.push(format!(
                        "land LF {:.1} m, sea LF {sea:.1?} m, ground {:.1} m",
                        m(frame.lift(fx, fz)),
                        m(s.ground_at(&frame, fx, fz))
                    ));
                    // The scene's terrains over it: the height each draws there (metres), the sea pass's, the far ones' (baked).
                    for en in e.scene.entities().iter().filter(|en| e.scene.drawable(en)) {
                        let wce_scene::render_scene::Payload::Terrain(tr) = &en.payload else { continue };
                        if let Some(y) = tr.ground_in(&en.world, fx as f32, fz as f32, None) {
                            out.push(format!(
                                "terrain {} {}x{} step {:.0} at {:.1} m{}{}{}",
                                en.id,
                                tr.nx,
                                tr.nz,
                                tr.step,
                                m(y),
                                if tr.sea_floor { " sea floor" } else { "" },
                                if tr.custom.is_some() { " custom" } else { "" },
                                if tr.material.as_ref().is_some_and(|mt| mt.baked) { " baked" } else { "" },
                            ));
                        }
                    }
                    let (cx, cy) = (v[0].floor() as i32, v[1].floor() as i32);
                    for (i, p) in frame.map.placements.iter().enumerate() {
                        let r = p.rect();
                        if (r[0]..r[2]).contains(&cx) && (r[1]..r[3]).contains(&cy) {
                            let (lx, lz) = p.to_map().inverse().apply(v[0], v[1]);
                            out.push(format!(
                                "{} {} at {},{} {}x{} turn {:#x} flipped {} climate {} (the map's {} {:?}) local ({lx:.1}, {lz:.1})",
                                p.location,
                                p.variation,
                                p.x,
                                p.y,
                                p.w,
                                p.h,
                                p.rotation,
                                p.flipped,
                                frame.climate_name(i),
                                p.climate,
                                frame.map.climate_of(p)
                            ));
                            out.push(format!("  its tile: {}", s.tile_note(&frame, i, (lx, lz))));
                        }
                    }
                }
                CommandResult::success(out.join("; "))
            })
        },
    );

    c.add(
        "terrain_far_wait",
        "terrain_far_wait [seconds]",
        "the Terrain tool: wait (scripts; default 900 s) until a campaign map's far material is made (every tile read)",
        |e, a| {
            let max = a.first().and_then(|v| v.parse::<u64>().ok()).unwrap_or(900);
            with_terrain(e, |t, _| {
                let Some(s) = t.view.streamer.as_ref() else { return CommandResult::fail("no map shown") };
                let t0 = std::time::Instant::now();
                while s.far_map().is_none() {
                    if t0.elapsed().as_secs() >= max {
                        return CommandResult::fail(format!("no far material after {max} s"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                CommandResult::success(format!("far material ready ({:.1?} waited)", t0.elapsed()))
            })
        },
    );

    c.add(
        "terrain_far_dump",
        "terrain_far_dump <file.png>",
        "the Terrain tool: a campaign map's far material's colour as the resolve shows it (the stored colour squared, as the shader \
         does), row 0 the map's north edge: to compare with the game's `s_far_diffuse_map` (docs/plans/campaign_tilemap.md)",
        |e, a| {
            let Some(path) = a.first().cloned() else { return CommandResult::fail("usage: terrain_far_dump <file.png>") };
            with_terrain(e, |t, _| {
                let Some(far) = t.view.streamer.as_ref().and_then(|s| s.far_map()) else {
                    return CommandResult::fail("no far material yet (terrain_far_wait)");
                };
                let png = wce_formats::png_file::PngFile {
                    width: far.size,
                    height: far.size,
                    bit_depth: 8,
                    color_type: 2,
                    pixels: far.diffuse.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
                    ..Default::default()
                };
                match png.encode().map(|b| std::fs::write(&path, b)) {
                    Ok(Ok(())) => CommandResult::success(format!("{} x {} written to {path}", far.size, far.size)),
                    _ => CommandResult::fail(format!("cannot write {path}")),
                }
            })
        },
    );

    c.add(
        "terrain_pick",
        "terrain_pick <x> <y>",
        "the Terrain tool: where the ray of a viewport pixel meets the shown map's LF",
        |e, a| {
            let (Some(x), Some(y)) = (a.first().and_then(|v| v.parse().ok()), a.get(1).and_then(|v| v.parse().ok())) else {
                return CommandResult::fail("usage: terrain_pick <x> <y>");
            };

            with_terrain(e, |t, e| {
                t.cursor = t.pick_at(e, x, y);
                match (t.cursor, t.cursor_line()) {
                    (Some((p, _)), Some(line)) => CommandResult::success(format!("{line}; at {:.2} {:.2} {:.2}", p.x, p.y, p.z)),
                    _ => {
                        // What a march along the ray over the LF finds (to tell a miss of the pyramid from a ray off the map).
                        let ray = e.viewport.ray(x, y);
                        let march = ray.zip(t.pick.as_ref()).and_then(|((o, d), p)| {
                            (0..200_000)
                                .map(|k| k as f32 * 0.5)
                                .find(|&k| {
                                    let q = o + d * k;
                                    q.y <= p.lf.height_at(q.x, q.z)
                                })
                                .map(|k| o + d * k)
                        });
                        CommandResult::fail(format!("no LF under that pixel (ray {ray:?}; a march finds {march:?})"))
                    }
                }
            })
        },
    );
}
