//! The weather tool's commands: everything the menus and panels do, plus the test commands (assert_*) the scripted checks use, and the old
//! weather_editor command-line flags (--view, --blend, --pick, --picker, --vdb-script, --no-flare), which the app forwards as commands.

use wce_editor::editor::Editor;
use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_editor_core::document::Document;
use wce_formats::xml_doc::{XmlDoc, decode_entities};
use wce_scene::render_scene::SourceRef;
use wce_vfs::normalize;
use wce_weather::sample_map_document::SampleMapDocument;
use wce_weather::xml_file_document::Op;

use crate::tool::{WeatherTool, active_xml, view_of, with_weather};

fn ok(m: impl Into<String>) -> CommandResult {
    CommandResult::success(m)
}

fn fail(m: impl Into<String>) -> CommandResult {
    CommandResult::fail(m)
}

/// `with_weather` for what works on the scene: fails when there is no renderer (a game the editor does not draw).
fn with_scene(e: &mut Editor, run: impl FnOnce(&mut WeatherTool, &mut Editor) -> CommandResult) -> CommandResult {
    if !e.has_renderer() {
        return fail(wce_editor::viewport::no_renderer(e));
    }

    with_weather(e, run)
}

/// C's strtof / strtoul on a whole argument: the leading number, 0 when there is none.
fn num(s: &str) -> f64 {
    wce_formats::c_num::strtod_prefix(s).map_or(0.0, |(v, _)| v)
}

fn int(s: &str) -> i64 {
    wce_formats::c_num::strtol(s).unwrap_or(0)
}

/// An element given as an index, or as the name of its first occurrence.
fn resolve_element(xml: &XmlDoc, token: &str) -> Option<usize> {
    if !token.is_empty() && token.bytes().all(|c| c.is_ascii_digit()) {
        return token.parse::<usize>().ok().filter(|&e| e < xml.elements().len());
    }

    xml.elements().iter().position(|e| e.name == token)
}

fn resolve_attr(xml: &XmlDoc, elem: usize, name: &str) -> Option<usize> {
    xml.elements()[elem].attrs.iter().position(|a| a.name == name)
}

/// `std::to_string` of a float: `%f`.
fn f(v: f32) -> String {
    format!("{v:.6}")
}

/// What the legacy weather editor wrote next to every shot (<shot>.png.txt): renderer, wind and particle state, for comparing runs and with
/// the game's dumps.
pub fn weather_diagnostics(e: &mut Editor, tool: &WeatherTool) -> String {
    let mut d = format!("status: {}\n", e.status_text());
    d += &format!("viewport sizes:{} x{}\n", e.viewport.size_trace(), e.viewport.frames_rendered);
    d += &format!("scene objects: {}\n", e.scene.entities().len());
    let Some(r) = e.renderer() else { return d };
    d += &format!("draws: {}, meshes: {}\n", r.draw_count(), r.mesh_count());
    d += &format!("cloud sprites: {}\n", r.cloud_sprites());
    d += &format!("sun visibility (lens flare): {}\n", f(r.sun_visibility()));
    {
        let p = r.particles();
        let fx = p.effect();
        d += &format!(
            "weather vfx: '{}' -> {}, {} emitters, {} particles\n",
            fx.definition.name,
            fx.definition.vfx1,
            fx.emitters.len(),
            p.alive()
        );
        for (i, em) in fx.emitters.iter().enumerate() {
            d += &format!("  emitter: {} / {} / {}: {} particles\n", em.library, em.instance, em.name, p.alive_of(i));
        }
    }

    let w = r.wind().clone();
    d += &format!(
        "wind: dir {} deg, strength {}, vfx ({} {}), g_wind ({} {})\n",
        f(r.wind_direction_degrees(&tool.last_params)),
        f(w.strength),
        f(w.vfx_velocity.x),
        f(w.vfx_velocity.z),
        f(w.smoothed.x),
        f(w.smoothed.y),
    );
    {
        let p = r.particles();
        for n in &p.effect().notes {
            d += &format!("  vfx note: {n}\n");
        }

        for err in p.errors() {
            d += &format!("  vfx error: {err}\n");
        }
    }

    for err in r.models().errors() {
        d += &format!("scene error: {err}\n");
    }

    for err in r.textures().errors() {
        d += &format!("texture error: {err}\n");
    }

    let (points, maps) = r.points_readback();
    d += &format!("points readback: {maps} maps, raw {} {} {} {}\n", f(points[0]), f(points[1]), f(points[2]), f(points[3]));
    d += &format!("sky cube face averages (+x -x +y -y +z -z): {}\n", r.engine_ambient_faces());
    d += &format!("luma black/white points: {} / {}\n", f(r.luma_black()), f(r.luma_white()));
    for err in r.errors() {
        d += &format!("render error: {err}\n");
    }

    for m in r.cbuffers().missing() {
        d += &format!("missing cb var: {m}\n");
    }

    d
}

pub fn register(c: &mut CommandRegistry<Editor>) {
    // ---- visual editing (visual.rs)
    c.add(
        "weather_sun_disc",
        "weather_sun_disc",
        "the sun disc's place in the viewport image (x y, pixels), for scripted drags; fails when it is out of view",
        |e, _| {
            with_weather(e, |t, e| match t.visual.sun_disc_px(e) {
                Some((x, y)) => ok(format!("{x} {y}")),
                None => fail("the sun's disc is not in view"),
            })
        },
    );

    c.add("weather_pick_focus", "weather_pick_focus", "the next click in the viewport sets the depth of field's focus", |e, _| {
        with_weather(e, |t, _| {
            t.visual.focus_armed = true;
            ok("")
        })
    });

    c.add(
        "weather_wind_tip",
        "weather_wind_tip",
        "the wind arrow head's place in the viewport image (x y, pixels), for scripted drags; fails when it is out of view",
        |e, _| {
            with_weather(e, |t, e| match t.visual.wind_tip_px(e) {
                Some((x, y)) => ok(format!("{x} {y}")),
                None => fail("the wind arrow is not in view"),
            })
        },
    );

    c.add(
        "weather_mix",
        "weather_mix <file> <t> | off",
        "cross-fade the open environment file with another (a path in the packs; t 0: this one, 1: the other) in the viewport, as the Mix \
         section does",
        |e, a| {
            if a.first().map(String::as_str) == Some("off") {
                return with_weather(e, |t, _| {
                    t.mix.stop();
                    ok("")
                });
            }

            let (Some(file), Some(t)) = (a.first().cloned(), a.get(1).map(|t| num(t) as f32)) else {
                return fail("usage: weather_mix <file> <t> | off");
            };
            with_scene(e, |tool, e| tool.mix.set(e, &file, t).map_or_else(fail, |()| ok("")))
        },
    );

    c.add(
        "weather_mix_save",
        "weather_mix_save <new path>",
        "save the mix (weather_mix) as a new .environment file of the project's loose folder",
        |e, a| {
            let Some(name) = a.first().cloned() else { return fail("usage: weather_mix_save <new path>") };
            with_weather(e, |t, e| {
                let doc = t.env_doc;
                t.mix.save(e, doc, &name).map_or_else(fail, |p| ok(format!("saved {p}")))
            })
        },
    );

    c.add(
        "weather_reference",
        "weather_reference <file.png> [over|corner|off] [opacity]",
        "load a reference screenshot and show it over the viewport (at the opacity), in its corner, or not",
        |e, a| {
            let Some(path) = a.first().cloned() else { return fail("usage: weather_reference <file.png> [over|corner|off] [opacity]") };
            let show = match a.get(1).map(String::as_str) {
                None | Some("over") => crate::reference::Show::Over,
                Some("corner") => crate::reference::Show::Corner,
                Some("off") => crate::reference::Show::Off,
                Some(x) => return fail(format!("{x}: over, corner or off")),
            };
            let opacity = a.get(2).map(|o| num(o) as f32);
            with_weather(e, |t, e| {
                if let Err(m) = t.reference.load(e, std::path::Path::new(&path)) {
                    return fail(m);
                }

                t.reference.show = show;
                if let Some(o) = opacity {
                    t.reference.opacity = o.clamp(0.0, 1.0);
                }

                ok("")
            })
        },
    );

    c.add(
        "weather_reference_compare",
        "weather_reference_compare <x> <y>",
        "compare the reference screenshot and the render at a pixel of the viewport image",
        |e, a| {
            let (Some(x), Some(y)) = (a.first().map(|v| int(v) as i32), a.get(1).map(|v| int(v) as i32)) else {
                return fail("usage: weather_reference_compare <x> <y>");
            };
            with_weather(e, |t, e| t.reference.compare_at(e, x, y).map_or_else(fail, |p| ok(crate::reference::describe(&p))))
        },
    );

    c.add("weather_sky_png", "weather_sky_png <file.png>", "test: write the Inspector's two sky strips side by side", |e, a| {
        let Some(path) = a.first().cloned() else { return fail("usage: weather_sky_png <file.png>") };
        with_weather(e, |t, e| t.sky.save_png(e, std::path::Path::new(&path)).map_or_else(fail, |()| ok("")))
    });

    c.add(
        "weather_gallery",
        "weather_gallery on|off|refresh [filter words]",
        "the Weather files panel's thumbnails (on) or list (off), its search set to the words; refresh: thumbnails again from the camera",
        |e, a| {
            let Some(what) = a.first().cloned() else { return fail("usage: weather_gallery on|off|refresh [filter words]") };
            let words = a[1..].join(" ");
            with_weather(e, |t, e| {
                match what.as_str() {
                    "on" => t.grid = true,
                    "off" => t.grid = false,
                    "refresh" => t.gallery.refresh(e),
                    _ => return fail("usage: weather_gallery on|off|refresh [filter words]"),
                }

                if !words.is_empty() {
                    t.filter = words.clone();
                    t.listing_dirty = true;
                }

                ok("")
            })
        },
    );

    c.add(
        "weather_without",
        "weather_without <fog|clouds|precipitation|tone curve|colour grading|depth of field> on|off",
        "leave a part of the file out of the viewport's light (a preview switch: the file keeps it)",
        |e, a| {
            let (name, on) = match a.split_last() {
                Some((last, rest)) if last == "on" || last == "off" => (rest.join(" "), last == "on"),
                _ => return fail("usage: weather_without <part> on|off"),
            };
            let Some(i) = crate::visual::SWITCHES.iter().position(|(n, _)| *n == name) else {
                return fail(format!("no preview switch '{name}'"));
            };
            with_weather(e, |t, _| {
                t.visual.without[i] = on;
                ok("")
            })
        },
    );

    c.add(
        "weather_fog_rings",
        "weather_fog_rings [on|off]",
        "draw where the fog over the ground reaches 25, 50 and 75 % (on / off); no argument: log those distances from the camera's spot",
        |e, a| {
            let on = match a.first().map(String::as_str) {
                Some("on") => Some(true),
                Some("off") => Some(false),
                None => None,
                _ => return fail("usage: weather_fog_rings [on|off]"),
            };
            with_scene(e, |t, e| {
                if let Some(on) = on {
                    t.visual.fog_rings = on;
                    return ok("");
                }

                let cam = e.viewport.camera();
                let ground = cam.target.y;
                let (rings, strongest) = crate::visual::fog_rings(&t.last_params, (cam.eye.y - ground).max(0.0), ground);
                let m = |x: Option<f32>| x.map_or_else(|| "-".to_owned(), |x| format!("{x:.0}"));
                ok(format!("25% {} m, 50% {} m, 75% {} m, strongest {:.0}%", m(rings[0]), m(rings[1]), m(rings[2]), strongest * 100.0))
            })
        },
    );

    c.add("weather_compare", "weather_compare on|off", "light the scene with the file as saved instead of the edits", |e, a| {
        let on = match a.first().map(String::as_str) {
            Some("on") => true,
            Some("off") => false,
            _ => return fail("usage: weather_compare on|off"),
        };
        with_weather(e, |t, _| {
            t.visual.compare = on;
            ok("")
        })
    });

    c.add("weather_tone_panel", "weather_tone_panel on|off", "open or close the Weather scene panel's tone curve and histogram", |e, a| {
        let open = match a.first().map(String::as_str) {
            Some("on") => true,
            Some("off") => false,
            _ => return fail("usage: weather_tone_panel on|off"),
        };
        with_weather(e, |t, _| {
            t.visual.open_tone = Some(open);
            ok("")
        })
    });

    c.add("sample", "sample <seed> <count>", "open a new sample map document (the old one goes)", |e, a| {
        with_scene(e, |t, e| {
            t.scene_seed = a.first().map_or(1, |s| int(s) as u32 as i32);
            t.scene_count = a.get(1).map_or(16, |s| (int(s) as i32).clamp(1, 100));
            t.reroll(e);
            ok("sample map")
        })
    });

    c.add("reroll", "reroll", "generate the sample map again with the current seed and count", |e, _| {
        with_scene(e, |t, e| {
            t.reroll(e);
            ok("")
        })
    });

    c.add("assert_offset", "assert_offset <item> dx dy dz [yaw_degrees]", "test: a sample map building has this placement", |e, a| {
        let doc = e.docs.order().iter().rev().copied().find(|&id| e.docs.find_as::<SampleMapDocument>(id).is_some());
        let (Some(id), true) = (doc, a.len() >= 4) else {
            return fail("usage: assert_offset <item> dx dy dz [yaw_degrees] (needs a sample map)");
        };
        let p = e.docs.find_as::<SampleMapDocument>(id).expect("found").placement(a[0].parse().unwrap_or(0));
        let want = [num(&a[1]) as f32, num(&a[2]) as f32, num(&a[3]) as f32];
        let degrees = p.yaw * 57.295_78;
        let same = (p.offset.x - want[0]).abs() < 1e-3
            && (p.offset.y - want[1]).abs() < 1e-3
            && (p.offset.z - want[2]).abs() < 1e-3
            && a.get(4).is_none_or(|y| (degrees - num(y) as f32).abs() < 1e-2);
        if same {
            ok("")
        } else {
            fail(format!("placement is ({}, {}, {}) yaw {}", f(p.offset.x), f(p.offset.y), f(p.offset.z), f(degrees)))
        }
    });

    // ---- the old command-line flags
    c.add(
        "view",
        "view <n>",
        "renderer view: 0 final, 1 HDR raw, 2 albedo, 3 normal, 4 specular, 5 depth, 6 sky cube, 7 bloom, 8 quarter, 9 tone mapped, 10 AO",
        |e, a| {
            let (Some(n), Some(r)) = (a.first(), e.renderer()) else { return fail("usage: view <n> (needs the renderer)") };
            r.settings.view = view_of(int(n).clamp(0, 10) as i32);
            ok("")
        },
    );

    c.add("pick", "pick <category>=<value>", "set a battle condition of the Weather files panel and turn them on (repeatable)", |e, a| {
        let Some((category, value)) = a.first().and_then(|x| x.split_once('=')) else { return fail("usage: pick <category>=<value>") };
        if !e.game().features.variation_db {
            return fail(crate::picker::no_database(e.game()));
        }

        with_weather(e, |t, _| {
            t.picker.set_pick(category, value);
            t.show_conditions();
            ok("")
        })
    });

    c.add(
        "picker",
        "picker pick|edit",
        "pick: the Weather files panel's battle conditions on; edit: the Weather database window",
        |e, a| {
            if !e.game().features.variation_db {
                return fail(crate::picker::no_database(e.game()));
            }

            with_weather(e, |t, _| {
                if a.first().is_some_and(|x| x == "edit") {
                    t.picker.open = true;
                } else {
                    t.show_conditions();
                }

                ok("")
            })
        },
    );

    c.add(
        "vdb-script",
        "vdb-script \"add-value:climate=X;save:both\"",
        "test: edit and save the weather database from a script",
        |e, a| {
            let Some(script) = a.first() else { return fail("usage: vdb-script \"<commands>\"") };
            if !e.game().features.variation_db {
                return fail(crate::picker::no_database(e.game()));
            }

            with_weather(e, |t, e| {
                t.picker.open = true;
                t.picker.set_script(script);
                let loaded = t.picker.ensure_loaded(e, &e.loose_dir());
                for path in t.picker.take_changed() {
                    e.loose_changed(&path);
                }

                if !loaded {
                    return fail("the database did not load");
                }

                ok(t.picker.message())
            })
        },
    );

    c.add(
        "assert_candidates",
        "assert_candidates <n> [file]",
        "test: the battle conditions pick n environment files, optionally including <file>",
        |e, a| {
            let Some(n) = a.first() else { return fail("usage: assert_candidates <n> [file]") };
            with_weather(e, |t, e| {
                if !t.picker.ensure_loaded(e, &e.loose_dir()) {
                    return fail("the database did not load");
                }

                let r = t.picker.candidates();
                if r.candidates.len() as u64 != n.parse::<u64>().unwrap_or(0) {
                    return fail(format!("{} candidates", r.candidates.len()));
                }

                if let Some(file) = a.get(1)
                    && !r.candidates.iter().any(|c| normalize(&c.filename) == normalize(file))
                {
                    return fail(format!("{file} is not a candidate"));
                }

                ok("")
            })
        },
    );

    c.add("no-flare", "no-flare", "turn the lens flare off", |e, _| {
        if let Some(r) = e.renderer() {
            r.settings.lens_flare = false;
        }

        ok("")
    });

    // ---- XML documents
    c.add(
        "edit_attr",
        "edit_attr <element index|name> <attribute> <value>",
        "set an attribute of the active weather file (one undo entry), the value as it is shown",
        |e, a| {
            let (Some(d), true) = (active_xml(e), a.len() >= 3) else {
                return fail("usage: edit_attr <element> <attribute> <value> (needs an open weather file)");
            };
            let Some(el) = resolve_element(d.xml(), &a[0]) else { return fail(format!("no element '{}'", a[0])) };
            let Some(attr) = resolve_attr(d.xml(), el, &a[1]) else { return fail(format!("no attribute '{}' on {}", a[1], a[0])) };
            d.set_attr_text(el, attr, &a[2], 0);
            ok("")
        },
    );

    c.add(
        "xml_op",
        "xml_op duplicate|remove|up|down|add_child|add_attr|remove_attr <element> [name] [value]",
        "structural edit of the active weather file (one undo entry)",
        |e, a| {
            let (Some(d), true) = (active_xml(e), a.len() >= 2) else { return fail("usage: xml_op <op> <element> [name] [value]") };
            let Some(el) = resolve_element(d.xml(), &a[1]) else { return fail(format!("no element '{}'", a[1])) };
            let name = a.get(2).map_or("", String::as_str);
            let value = a.get(3).map_or("", String::as_str);
            let mut attr = 0;
            let op = match a[0].as_str() {
                "duplicate" => Op::Duplicate,
                "remove" => Op::Remove,
                "up" => Op::MoveUp,
                "down" => Op::MoveDown,
                "add_child" => Op::AddChild,
                "add_attr" => Op::AddAttr,
                "remove_attr" => {
                    let Some(k) = resolve_attr(d.xml(), el, name) else { return fail(format!("no attribute '{name}'")) };
                    attr = k;
                    Op::RemoveAttr
                }

                other => return fail(format!("unknown operation '{other}'")),
            };

            let id = d.id();
            match d.structural(op, el, attr, name, value) {
                Err(err) => fail(err),
                Ok(sel) => {
                    e.selection.remove_document(id);
                    if let Some(s) = sel {
                        e.selection.set(SourceRef { doc: id, item: s as u64 });
                    }

                    ok("")
                }
            }
        },
    );

    c.add(
        "weather_inspector_filter",
        "weather_inspector_filter [text]",
        "the Inspector's Filter settings row: only the settings whose name has the text (none: every setting)",
        |e, a| {
            let text = a.join(" ");
            with_weather(e, |t, _| {
                t.inspect_state.filter = text;
                ok("")
            })
        },
    );

    c.add("revert_xml", "revert_xml", "undo every edit of the active weather file (also structural ones)", |e, _| {
        let Some(d) = active_xml(e) else { return fail("no weather file") };
        d.revert_all();
        let id = d.id();
        e.selection.remove_document(id);
        ok("")
    });

    c.add(
        "assert_xml_attr",
        "assert_xml_attr <element index|name> <attribute> <value>",
        "test: an attribute of the active weather file shows this value",
        |e, a| {
            let (Some(d), true) = (active_xml(e), a.len() >= 3) else {
                return fail("usage: assert_xml_attr <element> <attribute> <value>");
            };
            let Some(el) = resolve_element(d.xml(), &a[0]) else { return fail(format!("no element '{}'", a[0])) };
            let Some(attr) = resolve_attr(d.xml(), el, &a[1]) else { return fail(format!("no attribute '{}'", a[1])) };
            let now = String::from_utf8_lossy(&decode_entities(d.xml().attr_raw(el, attr))).into_owned();
            if now == a[2] { ok("") } else { fail(format!("value is '{now}'")) }
        },
    );

    c.add("assert_xml_elements", "assert_xml_elements N", "test: the active weather file has N elements", |e, a| {
        let (Some(d), Some(n)) = (active_xml(e), a.first()) else { return fail("usage: assert_xml_elements N") };
        let have = d.xml().elements().len();
        if have as u64 == n.parse::<u64>().unwrap_or(0) { ok("") } else { fail(format!("{have} elements")) }
    });

    c.add("diagnostics", "diagnostics <file.txt>", "write the renderer, wind and particle state to a text file", |e, a| {
        let Some(path) = a.first() else { return fail("usage: diagnostics <file.txt>") };
        with_weather(e, |t, e| {
            let text = weather_diagnostics(e, t);
            match std::fs::write(path, text) {
                Ok(()) => ok(""),
                Err(_) => fail(format!("cannot write {path}")),
            }
        })
    });

    c.add(
        "assert_saved",
        "assert_saved <path in the packs>",
        "test: the project has a loose copy of a game file (Save wrote it)",
        |e, a| {
            let Some(rel) = a.first() else { return fail("usage: assert_saved <path in the packs>") };
            if e.loose_copy(rel).is_some() { ok("") } else { fail("no such file") }
        },
    );

    register_definitions(c);
}

/// Runs `f` on the Weather definitions panel, its file read; a name argument resolved to its definition by `with_definition`.
fn with_definitions(
    e: &mut Editor,
    f: impl FnOnce(&mut crate::definitions_panel::DefinitionsPanel, &mut Editor) -> CommandResult,
) -> CommandResult {
    with_weather(e, |t, e| {
        if !t.definitions.ensure_loaded(e) {
            return fail(format!("cannot read {}", wce_weather::definitions::PATH));
        }

        f(&mut t.definitions, e)
    })
}

/// `with_definitions` for the definition named `name`.
fn with_definition(
    e: &mut Editor,
    name: &str,
    f: impl FnOnce(&mut crate::definitions_panel::DefinitionsPanel, &mut Editor, usize) -> CommandResult,
) -> CommandResult {
    with_definitions(e, |p, e| match p.find(name) {
        Some(elem) => f(p, e, elem),
        None => fail(format!("no definition '{name}'")),
    })
}

fn message(r: Result<String, String>) -> CommandResult {
    r.map_or_else(fail, ok)
}

/// The Weather definitions panel's commands (definitions_panel.rs). Names with spaces go in double quotes.
fn register_definitions(c: &mut CommandRegistry<Editor>) {
    c.add("weather_definitions", "weather_definitions [show|hide]", "show (default) or hide the Weather definitions panel", |e, a| {
        let show = a.first().is_none_or(|s| s != "hide");
        with_definitions(e, |p, _| {
            if show {
                p.show();
            } else {
                p.open = false;
            }

            ok("")
        })
    });

    c.add(
        "weather_definitions_set",
        "weather_definitions_set <name> <attribute> <value>",
        "set an attribute of a weather definition as typed (added when missing; one undo step)",
        |e, a| {
            let [name, attr, value] = a else { return fail("usage: weather_definitions_set <name> <attribute> <value>") };
            if attr == "name" {
                return fail("names change with weather_definitions_rename");
            }

            with_definition(e, name, |p, _, elem| p.set(elem, attr, value, 0).map_or_else(fail, |()| ok("")))
        },
    );

    c.add(
        "weather_definitions_unset",
        "weather_definitions_unset <name> <attribute>",
        "take an attribute of a weather definition away (an effect set to none)",
        |e, a| {
            let [name, attr] = a else { return fail("usage: weather_definitions_unset <name> <attribute>") };
            with_definition(e, name, |p, _, elem| p.remove_attr(elem, attr).map_or_else(fail, |()| ok("")))
        },
    );

    c.add("weather_definitions_add", "weather_definitions_add", "add a definition (no wind, no effect); prints its name", |e, _| {
        with_definitions(e, |p, _| {
            let elem = match p.add() {
                Ok(elem) => elem,
                Err(err) => return fail(err),
            };

            ok(p.names().into_iter().find(|n| p.find(n) == Some(elem)).unwrap_or_default())
        })
    });

    c.add(
        "weather_definitions_duplicate",
        "weather_definitions_duplicate <name>",
        "a copy of a definition after it, named '<name> copy'; prints its name",
        |e, a| {
            let Some(name) = a.first() else { return fail("usage: weather_definitions_duplicate <name>") };
            with_definition(e, name, |p, _, elem| match p.duplicate(elem) {
                Ok(copy) => ok(p.names().into_iter().find(|n| p.find(n) == Some(copy)).unwrap_or_default()),
                Err(err) => fail(err),
            })
        },
    );

    c.add(
        "weather_definitions_delete",
        "weather_definitions_delete <name>",
        "delete a definition (undoable until saved; 'none' is refused); prints how many files name it",
        |e, a| {
            let Some(name) = a.first().cloned() else { return fail("usage: weather_definitions_delete <name>") };
            with_definition(e, &name, |p, e, elem| {
                let users = crate::definitions_panel::users_now(e, &name).files.len();
                p.delete(elem).map_or_else(fail, |m| ok(format!("{m} {users} file(s) name it.")))
            })
        },
    );

    c.add(
        "weather_definitions_rename",
        "weather_definitions_rename <old> <new>",
        "rename a definition as the dialog does: with files naming it, the file is saved and they are written into the project",
        |e, a| {
            let [old, new] = a else { return fail("usage: weather_definitions_rename <old> <new>") };
            with_definition(e, old, |p, e, elem| {
                let users = crate::definitions_panel::users_now(e, old);
                message(p.rename(e, elem, old, new, &users))
            })
        },
    );

    c.add(
        "weather_definitions_users",
        "weather_definitions_users <name>",
        "the environment and lighting files that name a definition: their count, then the files",
        |e, a| {
            let Some(name) = a.first() else { return fail("usage: weather_definitions_users <name>") };
            let users = crate::definitions_panel::users_now(e, name);
            ok(format!("{} {}", users.files.len(), users.files.join(" ")))
        },
    );

    c.add("weather_definitions_save", "weather_definitions_save", "save the weather definitions into the project", |e, _| {
        with_definitions(e, |p, e| message(p.save(e)))
    });

    c.add("weather_definitions_undo", "weather_definitions_undo", "undo the panel's last edit", |e, _| {
        with_definitions(e, |p, _| if p.undo() { ok("") } else { fail("nothing to undo") })
    });

    c.add("weather_definitions_redo", "weather_definitions_redo", "redo the panel's last undone edit", |e, _| {
        with_definitions(e, |p, _| if p.redo() { ok("") } else { fail("nothing to redo") })
    });

    c.add(
        "weather_definitions_write",
        "weather_definitions_write <file>",
        "test: write the weather definitions as the panel has them (unsaved edits too) to a file",
        |e, a| {
            let Some(path) = a.first().cloned() else { return fail("usage: weather_definitions_write <file>") };
            with_definitions(e, |p, _| match p.bytes().map(|b| std::fs::write(&path, b)) {
                Some(Ok(())) => ok(""),
                _ => fail(format!("cannot write {path}")),
            })
        },
    );

    c.add(
        "assert_weather_definition",
        "assert_weather_definition <name> <attribute> <value>",
        "test: a definition's attribute has this value (- for missing)",
        |e, a| {
            let [name, attr, want] = a else { return fail("usage: assert_weather_definition <name> <attribute> <value>") };
            with_definition(e, name, |p, _, elem| {
                let bytes = p.bytes().unwrap_or_default();
                let have = XmlDoc::parse(bytes).ok().and_then(|x| x.get(elem, attr)).unwrap_or_else(|| "-".to_owned());
                if have == *want { ok("") } else { fail(format!("{attr} is {have}")) }
            })
        },
    );
}
