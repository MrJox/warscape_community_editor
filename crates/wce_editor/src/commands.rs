//! The editor's built-in commands: the menu actions, the script controls and the test assertions.

use std::path::PathBuf;
use std::time::Instant;

use dear_imgui_sys as sys;
use wce_editor_core::camera_controller::CameraMode;
use wce_editor_core::command_registry::{CommandRegistry, CommandResult, read_script};
use wce_editor_core::document::Document;
use wce_foundation::log::{self, LogLevel};
use wce_foundation::math::{Float3, cross, length, normalize, translation};
use wce_foundation::profile;
use wce_render::renderer::Renderer;
use wce_scene::camera::Camera;
use wce_scene::render_scene::{DocumentId, Payload, SourceRef};

use crate::editor::{Answer, Editor, PromptKind};
use crate::gui;
use crate::viewport::{self, GizmoMode};

pub(crate) fn ok(m: impl Into<String>) -> CommandResult {
    CommandResult::success(m)
}

pub(crate) fn fail(m: impl Into<String>) -> CommandResult {
    CommandResult::fail(m)
}

/// The whole string as a float (strtof with nothing left over).
fn parse_float(s: &str) -> Option<f32> {
    s.parse().ok()
}

/// The whole string as an unsigned number.
fn parse_u64(s: &str) -> Option<u64> {
    s.parse().ok()
}

/// C's atoi: the leading integer, 0 when there is none.
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let digits = s
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    s[..digits].parse::<i64>().map_or(0, |v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
}

/// C's atof: the longest leading float, 0 when there is none.
fn atof(s: &str) -> f64 {
    let s = s.trim_start();
    (1..=s.len()).rev().filter(|&n| s.is_char_boundary(n)).find_map(|n| s[..n].parse::<f64>().ok()).unwrap_or(0.0)
}

/// A pixel of the viewport's image along a side of `n`: a whole number, or a percentage of the side (`50%`).
fn pixel(s: &str, n: u32) -> Option<i32> {
    match s.strip_suffix('%') {
        Some(p) => parse_float(p).filter(|p| p.is_finite()).map(|p| (p / 100.0 * n as f32) as i32),
        None => s.parse().ok(),
    }
}

/// The view of `cam_top`: the point it looks down on (scene x, z), its height in scene units and its heading in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TopView {
    x: f32,
    z: f32,
    height: f32,
    heading: f32,
}

impl TopView {
    /// `[centre] x z height [heading | north]`; `north`: the map's north in the scene (x, z), up in the view when asked for.
    fn parse(a: &[String], battle_centre: [f32; 2], north: [f32; 2]) -> Option<Self> {
        let from_centre = a.first().is_some_and(|w| w == "centre");
        let a = &a[usize::from(from_centre)..];
        let (v, heading) = match a {
            [v @ .., last] if v.len() == 3 => (v, if last == "north" { north[0].atan2(north[1]) } else { parse_float(last)?.to_radians() }),
            v => (v, 0.0),
        };
        let [x, z, height] = v else { return None };
        let (x, z, height) = (parse_float(x)?, parse_float(z)?, parse_float(height)?);
        if ![x, z, height, heading].iter().all(|v| v.is_finite()) || height <= 0.0 {
            return None;
        }

        // From the centre along the view's own axes (right and up): with `north`, the map's east and north.
        let (s, c) = heading.sin_cos();
        let (x, z) = if from_centre { (battle_centre[0] + x * c + z * s, battle_centre[1] - x * s + z * c) } else { (x, z) };
        Some(Self { x, z, height: height.clamp(5.0, 20000.0), heading })
    }
}

/// A document is named by its id, "active" (the active tool's), its kind (the first one: tile, environment, ...) or part of its title.
fn resolve_doc(e: &Editor, spec: &str) -> Option<DocumentId> {
    if spec.is_empty() || spec == "active" {
        return e.docs.active().map(|d| d.id());
    }

    if let Some(id) = parse_u64(spec) {
        return e.docs.find(id as DocumentId).map(|d| d.id());
    }

    let order = e.docs.order();
    let find = |f: &dyn Fn(&dyn Document) -> bool| order.iter().copied().find(|&id| e.docs.find(id).is_some_and(f));
    find(&|d| d.kind() == spec).or_else(|| {
        let want = spec.to_lowercase();
        find(&|d| d.title().to_lowercase().contains(&want))
    })
}

const PANELS: [&str; 6] = ["viewport", "inspector", "assets", "log", "history", "imports"];
const PANEL_TITLES: [&str; 6] = ["Viewport", "Inspector", "Assets", "Log", "History", "Imported assets"];

fn panel_flag<'a>(e: &'a mut Editor, name: &str) -> Option<&'a mut bool> {
    let p = &mut e.panels;
    Some(match name {
        "viewport" => &mut p.viewport,
        "inspector" => &mut p.inspector,
        "assets" => &mut p.assets,
        "log" => &mut p.log,
        "history" => &mut p.history,
        "imports" => &mut p.imports,
        _ => return None,
    })
}

fn first_selected_transform(e: &Editor) -> Option<(SourceRef, wce_foundation::math::Float4x4)> {
    let first = *e.selection.items().first()?;
    e.docs.find(first.doc)?.item_transform(first).map(|w| (first, w))
}

pub fn register_builtin(c: &mut CommandRegistry<Editor>) {
    c.add("help", "help [name]", "list the commands, or show one", |e, a| {
        if let Some(name) = a.first() {
            return e.commands().find(name).map_or_else(|| fail("unknown command"), |x| ok(format!("{} - {}", x.usage, x.help)));
        }

        ok(e.commands().entries().map(|x| format!("{}\n", x.usage)).collect::<String>())
    });

    c.add(
        "changelog",
        "changelog [updated]",
        "show the changelog (Help > Changelog); `updated`: as after an update, the versions since the last one seen",
        |e, a| {
            e.show_changelog(a.first().is_some_and(|x| x == "updated"));
            ok("changelog shown")
        },
    );

    crate::lods_window::register(c);

    c.add("echo", "echo text...", "write to the log", |_, a| {
        log::info(a.join(" "));
        ok("")
    });

    c.add("perf", "perf [reset | full]", "frame times (mean / p95 / worst) of the last frames, the GPU time per pass and, with `full`, the CPU scope timers and the slowest frame's", |e, a| {
        if a.first().is_some_and(|x| x == "reset") {
            e.perf.reset();
            profile::reset();
            if let Some(r) = e.renderer() {
                r.gpu_timer().reset();
            }

            return ok("perf counters reset");
        }

        let mut r = e.perf.report();
        if let Some(rd) = e.renderer() {
            let s = *rd.draw_stats();
            r += &format!(
                "  draw set: {} items, {} models, {} batches, {} models still loading | last frame: {} views, {} instances, {} draw calls, {:.2} M triangles (camera view: {} instances incl. {} terrain patches, {:.2} M triangles; shadow maps: {} instances, {:.2} M triangles)\n",
                s.items, s.models, s.batches, s.waiting_models, s.views, s.instances, s.draw_calls, s.triangles as f64 * 1e-6, s.camera_instances, s.terrain_patches,
                s.camera_triangles as f64 * 1e-6, s.shadow_instances, s.shadow_triangles as f64 * 1e-6,
            );
            r += &format!("  terrain (all views): {} entities walked, {} patches tested, {} drawn
", s.terrain_entities, s.terrain_tested, s.terrain_drawn);
            r += &rd.gpu_timer().report();
        }

        if a.first().is_some_and(|x| x == "full") {
            r += "  CPU scopes:\n";
            r += &profile::report(false, 0.05);
            r += &profile::slowest_frame(0.05);
        }

        log::info(format!("perf:\n{r}"));
        ok(r)
    });

    c.add(
        "mem",
        "mem [reset]",
        "the heap's live bytes and its peak (since the start or the last reset), and the renderer's video memory by kind",
        |e, a| {
            let mut note = wce_foundation::heap::note();
            if let Some(r) = e.renderer() {
                note = format!("{note}; {}", r.gpu_census());
            }
            if a.first().is_some_and(|v| v == "reset") {
                wce_foundation::heap::reset_peak();
            }

            CommandResult::success(note)
        },
    );

    c.add("profile", "profile [reset]", "the CPU scope timers (total, calls, worst) sorted by time", |_, a| {
        let r = profile::report(a.first().is_some_and(|x| x == "reset"), 0.01);
        log::info(format!("profile:\n{r}"));
        ok(r)
    });

    c.add(
        "wait_loaded",
        "wait_loaded [timeout seconds]",
        "script: wait until every model and texture the scene needs has loaded (reports how long that took)",
        |e, a| {
            let now = Instant::now();
            let start = *e.wait_loaded_start.get_or_insert(now);
            let timeout = a.first().map_or(60.0, |t| atof(t));
            let elapsed = now.duration_since(start).as_secs_f64();
            let busy = e.renderer().is_some_and(|r| r.models().pending() > 0 || r.textures().upgrades_pending() > 0);
            if busy && elapsed < timeout {
                return ok("").again();
            }

            e.wait_loaded_start = None;
            ok(format!("{} after {elapsed:.2} s", if busy { "still loading" } else { "loaded" }))
        },
    );

    c.add(
        "gfx", "gfx <shadows|ssao|fog|clouds|cloud_shadows|lens_flare|vignette|depth_of_field|distortion|god_rays> on|off | gfx lod_scale <x> | gfx min_pixels <x> | gfx <shadow_quality|water_quality|sky_quality|effects_quality|building_quality|aa|texture_filtering> <level> | gfx view <final|hdr|albedo|normal|specular|depth|ao>",
        "renderer features and the detail settings of the tile views (speed against quality)", |e, a| {
            let Some(r) = e.renderer() else { return fail("no renderer") };
            if a.len() != 2 {
                return fail("usage: gfx <name> on|off");
            }

            match a[0].as_str() {
                "lod_scale" => r.settings.lod_scale = atof(&a[1]) as f32,
                // The auto exposure settled every frame (on / off): comparisons with a capture's settled frame.
                "settled_exposure" => r.settings.settled_exposure = a[1] == "on",
                // The cloud shade's offset (x,y in 0..1), as a capture's `g_cloud_shade_params.xy`: comparisons at the game's clouds.
                "cloud_shade" => {
                    let v: Vec<f32> = a[1].split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    let [x, y] = v[..] else { return fail("usage: gfx cloud_shade <x>,<y>") };
                    r.set_cloud_shade([x, y]);
                }
                "min_pixels" => r.settings.min_pixels = atof(&a[1]) as f32,
                "shadow_min_texels" => r.settings.shadow_min_texels = atof(&a[1]) as f32,
                // The game's graphics options' levels until the settings apply again (scripted comparisons of the levels).
                "shadow_quality" => r.settings.shadow_quality = atof(&a[1]) as i32,
                "water_quality" => r.settings.water_quality = atof(&a[1]) as i32,
                "sky_quality" => r.settings.sky_quality = atof(&a[1]) as i32,
                "effects_quality" => r.settings.effects_quality = atof(&a[1]) as i32,
                "building_quality" => r.settings.building_quality = atof(&a[1]) as i32,
                "aa" => r.settings.aa = atof(&a[1]) as i32,
                "texture_filtering" => r.settings.texture_filtering = atof(&a[1]) as i32,
                "view" => {
                    use wce_render::renderer::View;
                    r.settings.view = match a[1].as_str() {
                        "final" => View::Final,
                        "hdr" => View::HdrRaw,
                        "albedo" => View::Albedo,
                        "normal" => View::Normal,
                        "specular" => View::Specular,
                        "depth" => View::Depth,
                        "ao" => View::Ao,
                        _ => return fail(format!("unknown view '{}' (final, hdr, albedo, normal, specular, depth, ao)", a[1])),
                    };
                }

                _ => {
                    let on = a[1] != "off" && a[1] != "0";
                    let flag = match a[0].as_str() {
                        "shadows" => &mut r.settings.shadows,
                        "ssao" => &mut r.settings.ssao,
                        "fog" => &mut r.settings.fog,
                        "clouds" => &mut r.settings.clouds,
                        "lens_flare" => &mut r.settings.lens_flare,
                        "vignette" => &mut r.settings.vignette,
                        "depth_of_field" => &mut r.settings.depth_of_field,
                        "distortion" => &mut r.settings.distortion,
                        "god_rays" => &mut r.settings.god_rays,
                        // gfx_cloud_shadows (Rome 2's and Thrones' option, off by default; the captures' game had it on).
                        "cloud_shadows" => &mut r.settings.cloud_shadows,
                        _ => return fail(format!("unknown feature '{}'", a[0])),
                    };

                    *flag = on;
                    return ok(format!("{}{}", a[0], if on { " on" } else { " off" }));
                }
            }

            ok("")
        },
    );

    c.add(
        "frame_cap",
        "frame_cap [fps | 0]",
        "the frame rate cap of interactive sessions (0: none), kept in the settings; no argument: log it",
        |e, a| match a.first() {
            None => ok(format!("frame cap {}", e.frame_cap())),
            Some(v) => match v.parse::<u32>() {
                Ok(fps) => {
                    e.set_frame_cap(fps);
                    ok(format!("frame cap {fps}"))
                }

                Err(_) => fail("usage: frame_cap [fps | 0]"),
            },
        },
    );

    c.add(
        "vsync",
        "vsync on|off",
        "present with or without waiting for the monitor (off: frame rate is the real cost of a frame)",
        |e, a| {
            if a.len() != 1 {
                return fail("usage: vsync on|off");
            }

            e.vsync = a[0] != "off" && a[0] != "0";
            ok(if e.vsync { "vsync on" } else { "vsync off" })
        },
    );

    c.add("frames", "frames N", "script: wait N rendered frames", |_, a| match a.first().and_then(|x| parse_u64(x)) {
        Some(n) => ok("").wait(n.min(100_000) as i32),
        None => fail("usage: frames N"),
    });

    c.add("quit", "quit [exit code]", "leave the editor", |e, a| {
        let code = a.first().and_then(|x| parse_u64(x)).unwrap_or(0);
        e.request_quit(code as i32);
        ok("")
    });

    c.add("tool", "tool <id>", "switch the active tool (weather, tile, ...)", |e, a| {
        let Some(id) = a.first() else { return fail("usage: tool <id>") };
        if e.set_tool(id) {
            ok("")
        } else if e.tool_ids().iter().any(|t| t == id) {
            fail(format!("the tool '{id}' is not available for {}", e.game().display_name))
        } else {
            fail(format!("no tool '{id}'"))
        }
    });

    c.add("assert_tool", "assert_tool <id>", "test: the active tool is <id> (after a frame)", |e, a| {
        let Some(id) = a.first() else { return fail("usage: assert_tool <id>") };
        let active = e.active_tool_id();
        if !active.is_empty() && active == id {
            ok("")
        } else {
            fail(format!("active tool is {}", if active.is_empty() { "none" } else { active }))
        }
    });

    // A tool has one document: opening another file in it closes the open one, which needs `save` or `discard` when it has unsaved changes.
    c.add(
        "open", "open <path> [disk] [save|discard]",
        "open a file from the game packs (or from disk) in its tool, in place of the tool's document (with unsaved changes: `save` or `discard` them)", |e, a| {
            let Some(path) = a.first() else { return fail("usage: open <path> [disk] [save|discard]") };
            let packs = !a.iter().skip(1).any(|w| w == "disk");
            e.replace_answer = a.iter().skip(1).find_map(|w| match w.as_str() {
                "save" => Some(Answer::Save),
                "discard" => Some(Answer::Discard),
                _ => None,
            });

            let r = e.open_path(path, packs, true);
            e.replace_answer = None;
            r.map_or_else(fail, ok)
        },
    );

    c.add(
        "open_prompt",
        "open_prompt <path> [disk]",
        "what an open does in the menus: opens at once, or asks about the unsaved changes of the tool's document first",
        |e, a| {
            let Some(path) = a.first() else { return fail("usage: open_prompt <path> [disk]") };
            let packs = !(a.len() > 1 && a[1] == "disk");
            let script = std::mem::replace(&mut e.in_script, false);
            let r = e.open_path(path, packs, true);
            e.in_script = script;
            r.map_or_else(fail, ok)
        },
    );

    // Closing asks about unsaved changes (the menu opens a prompt; a script says what to do with them).
    c.add(
        "close",
        "close [document] [save|discard]",
        "close a document (default the active one); with unsaved changes it needs `save` or `discard`",
        |e, a| {
            let mut how = "";
            let mut spec = "";
            for w in a {
                if w == "save" || w == "discard" {
                    how = w;
                } else {
                    spec = w;
                }
            }

            let Some(id) = resolve_doc(e, spec) else { return fail("no document") };
            let d = e.docs.find(id).expect("resolved");
            if d.modified() {
                if how.is_empty() {
                    return fail(format!("{} has unsaved changes: close save | close discard", d.title()));
                }

                if how == "save"
                    && let Err(msg) = e.docs.save_one(id)
                {
                    return fail(msg);
                }
            }

            e.close_document(id);
            ok("")
        },
    );

    c.add("close_all", "close_all [save|discard]", "close every document; with unsaved changes it needs `save` or `discard`", |e, a| {
        let unsaved = e.docs.unsaved();
        if !unsaved.is_empty() && a.is_empty() {
            return fail(format!("{} document(s) have unsaved changes: close_all save | close_all discard", unsaved.len()));
        }

        if !unsaved.is_empty() && a[0] == "save" {
            let mut msgs = vec![];
            if !e.docs.save_all(&mut msgs) {
                return fail(msgs.pop().unwrap_or_else(|| "cannot save".to_owned()));
            }
        }

        for id in e.docs.order().to_vec() {
            e.close_document(id);
        }

        ok("")
    });

    c.add(
        "close_prompt",
        "close_prompt [document]",
        "what File > Close document does: closes at once, or opens the unsaved-changes prompt",
        |e, a| {
            let Some(id) = resolve_doc(e, a.first().map_or("", String::as_str)) else { return fail("no document") };
            e.ask_close(id);
            ok("")
        },
    );

    c.add(
        "quit_prompt",
        "quit_prompt",
        "what File > Quit and the window's close button do: quits at once, or opens the unsaved-changes prompt",
        |e, _| {
            e.ask_quit();
            ok("")
        },
    );

    c.add("answer", "answer save|discard|cancel", "answer the unsaved-changes prompt", |e, a| {
        let answer = match a.first().map(String::as_str) {
            Some("save") => Answer::Save,
            Some("discard") => Answer::Discard,
            Some("cancel") => Answer::Cancel,
            _ => return fail("usage: answer save|discard|cancel"),
        };

        e.answer_prompt(answer).map_or_else(fail, ok)
    });

    c.add(
        "assert_prompt",
        "assert_prompt none|close|quit|replace [N]",
        "test: the unsaved-changes prompt is closed / asking about closing / quitting / opening another file in a tool (about N documents)",
        |e, a| {
            let Some(want) = a.first() else { return fail("usage: assert_prompt none|close|quit|replace [N]") };
            let want = match want.as_str() {
                "close" => PromptKind::Close,
                "quit" => PromptKind::Quit,
                "replace" => PromptKind::Replace,
                _ => PromptKind::None,
            };

            let kind = e.prompt_kind();
            if kind != want {
                let now = match kind {
                    PromptKind::Close => "close",
                    PromptKind::Quit => "quit",
                    PromptKind::Replace => "replace",
                    PromptKind::None => "closed",
                };

                return fail(format!("the prompt is {now}"));
            }

            let listed = e.prompt_documents().len();
            if a.len() > 1 && listed as u64 != a[1].parse::<u64>().unwrap_or(0) {
                return fail(format!("the prompt lists {listed} documents"));
            }

            ok("")
        },
    );

    c.add("expect_fail", "expect_fail <command...>", "test: the command fails (the script goes on)", |e, a| {
        let Some(name) = a.first() else { return fail("usage: expect_fail <command...>") };
        let r = CommandRegistry::run_args(e, name, &a[1..]);
        if r.ok { fail(format!("'{name}' succeeded: {}", r.message)) } else { ok(r.message) }
    });

    c.add(
        "game_file",
        "game_file <path in the packs> <file> [--packs]",
        "test: write a game file as the editor reads it (a loose folder's copy first; --packs: as the packs have it) to a file on disk",
        |e, a| {
            let (Some(path), Some(to)) = (a.first(), a.get(1)) else {
                return fail("usage: game_file <path in the packs> <file> [--packs]");
            };
            let packs_only = a.iter().skip(2).any(|x| x == "--packs");
            let Some(vfs) = e.vfs() else { return fail("the game packs are not mounted") };
            let Some(&pack) = vfs.owners(path).iter().find(|&&i| !packs_only || !vfs.packs()[i].loose) else {
                return fail(format!("no pack or folder has {path}"));
            };
            let bytes = match vfs.read_from(pack, path) {
                Ok(b) => b,
                Err(err) => return fail(err.to_string()),
            };

            let to = std::path::PathBuf::from(to);
            if let Some(p) = to.parent() {
                let _ = std::fs::create_dir_all(p);
            }

            std::fs::write(&to, bytes).map_or_else(|err| fail(format!("{}: {err}", to.display())), |()| ok(""))
        },
    );

    c.add(
        "game_list",
        "game_list <prefix> <text> <file>",
        "test: write the paths of the mounted game files under a prefix (`/`: all) that contain a text, one a line, to a file on disk",
        |e, a| {
            let (Some(prefix), Some(text), Some(to)) = (a.first(), a.get(1), a.get(2)) else {
                return fail("usage: game_list <prefix> <text> <file>");
            };
            let Some(files) = e.files() else { return fail("the game packs are not mounted") };
            let prefix = if prefix == "/" { "" } else { prefix.as_str() };
            let text = text.to_lowercase();
            let found: Vec<String> = files.list(prefix, "").into_iter().filter(|p| p.to_lowercase().contains(&text)).collect();
            std::fs::write(
                to,
                found.join(
                    "
",
                ),
            )
            .map_or_else(|err| fail(format!("{to}: {err}")), |()| ok(format!("{} paths", found.len())))
        },
    );

    c.add("documents", "documents", "list the open documents (id, tool, kind, title, unsaved, visible)", |e, _| {
        let mut s = String::new();
        for &id in e.docs.order() {
            let Some(d) = e.docs.find(id) else { continue };
            s += &format!(
                "{id}  {}  {}  {}{}{}{}{}\n",
                e.docs.tool_of(id),
                d.kind(),
                d.title(),
                if d.modified() { "  *" } else { "" },
                if e.docs.visible(&e.scene, id) { "" } else { "  (hidden)" },
                if id == e.docs.active_id() { "  <active>" } else { "" },
                if Some(id) == e.weather_preview_document() { "  <weather preview>" } else { "" },
            );
        }

        log::info(format!("documents:\n{s}"));
        ok(s)
    });

    c.add("assert_layer_visible", "assert_layer_visible <document> 0|1", "test: the layer of a document is (not) shown", |e, a| {
        if a.len() < 2 {
            return fail("usage: assert_layer_visible <document> 0|1");
        }

        let Some(id) = resolve_doc(e, &a[0]) else { return fail(format!("no document '{}'", a[0])) };
        let shown = e.docs.visible(&e.scene, id);
        if shown == (a[1] != "0") { ok("") } else { fail(format!("the layer is {}", if shown { "shown" } else { "hidden" })) }
    });

    c.add(
        "assert_env", "assert_env <field> <value>",
        "test: the environment the viewport shows has this value (sun_elevation, sun_azimuth, fog_distance_start, has_sky, blend_t, sun_scale, use_dof, dof_focus)", |e, a| {
            if a.len() < 2 {
                return fail("usage: assert_env <field> <value>");
            }

            let env = e.scene.environment.resolved();
            let now = match a[0].as_str() {
                "sun_elevation" => env.sun_elevation,
                "sun_azimuth" => env.sun_azimuth,
                "fog_distance_start" => env.fog_distance_start,
                "has_sky" => f32::from(u8::from(env.has_sky)),
                "sun_scale" => env.sun_scale,
                "use_dof" => f32::from(u8::from(env.use_dof)),
                "dof_focus" => env.dof_focus[0],
                "blend_t" => e.scene.environment.blend_t,
                other => return fail(format!("unknown field '{other}'")),
            };

            let want = atof(&a[1]) as f32;
            if (now - want).abs() < 1e-3 * want.abs().max(1.0) { ok("") } else { fail(format!("{} is {now:.6}", a[0])) }
        },
    );

    c.add("assert_preview", "assert_preview <file | none>", "test: the weather preview is this file of the packs (or off)", |e, a| {
        let Some(spec) = a.first() else { return fail("usage: assert_preview <file|none>") };
        let now = e.weather_preview().unwrap_or("none").to_owned();
        let want = if spec == "none" { "none".to_owned() } else { wce_vfs::normalize(spec) };
        if now == want { ok("") } else { fail(format!("the preview is {now}")) }
    });

    c.add("save", "save [document]", "save a document (default the active one)", |e, a| {
        let Some(id) = resolve_doc(e, a.first().map_or("", String::as_str)) else { return fail("no document") };
        let r = e.docs.save_one(id);
        e.follow_saves();
        r.map_or_else(fail, ok)
    });

    c.add(
        "save_as_start",
        "save_as_start [document]",
        "where File > Save as starts for a document (default the active one), and the folder its dialog opens",
        |e, a| {
            let Some(id) = resolve_doc(e, a.first().map_or("", String::as_str)) else { return fail("no document") };
            let start = e.save_as_start(id);
            let (dir, name) = crate::steam_detect::dialog_start(&start);
            ok(format!(
                "{} (opens {}, name '{name}')",
                start.display(),
                dir.map_or_else(|| "nowhere in particular".to_owned(), |d| d.display().to_string())
            ))
        },
    );

    c.add(
        "revert_to_game",
        "revert_to_game [document]",
        "delete the project's copy of a game file and open the packs' file in its place (unsaved changes are lost)",
        |e, a| {
            let Some(id) = resolve_doc(e, a.first().map_or("", String::as_str)) else { return fail("no document") };
            e.revert_to_game(id).map_or_else(fail, ok)
        },
    );

    c.add("save_all", "save_all", "save every modified document", |e, _| {
        let mut msgs = vec![];
        let all = e.docs.save_all(&mut msgs);
        e.follow_saves();
        let s = msgs.join("; ");
        if all { ok(s) } else { fail(s) }
    });

    c.add(
        "autosave_now",
        "autosave_now",
        "copy the modified documents into the projects' autosave folder now (docs/plans/autosave.md)",
        |e, _| e.autosave_run().map_or_else(fail, |n| ok(format!("{n} cop{} written", if n == 1 { "y" } else { "ies" }))),
    );

    c.add(
        "autosave_abandon",
        "autosave_abandon",
        "test: leave this session's autosaved copies behind as a crash would (the quit that follows does not delete them)",
        |e, _| {
            e.abandon_autosave();
            ok("")
        },
    );

    c.add("autosave_status", "autosave_status", "autosave's settings and this session's copies", |e, _| ok(e.autosave_status()));

    c.add(
        "autosave_found",
        "autosave_found",
        "the autosaved copies sessions that did not end cleanly left, numbered for autosave_restore and autosave_discard",
        |e, _| {
            let found = e.autosave_found();
            let lines = found
                .iter()
                .enumerate()
                .map(|(n, f)| {
                    format!(
                        "{n}: {} ({}, {} cop{})",
                        f.meta.title,
                        f.meta.kind,
                        f.meta.copies.len(),
                        if f.meta.copies.len() == 1 { "y" } else { "ies" }
                    )
                })
                .collect::<Vec<_>>();
            ok(if lines.is_empty() { "none".to_owned() } else { lines.join("; ") })
        },
    );

    c.add(
        "autosave_restore",
        "autosave_restore <n> [copy]",
        "restore autosave_found's document n from its newest copy (or copy, 0 the oldest): it opens modified, Save writes it into the project",
        |e, a| {
            let found = e.autosave_found();
            let Some(f) = a.first().and_then(|n| n.parse::<usize>().ok()).and_then(|n| found.get(n)) else { return fail("no such autosave") };
            let copy = a.get(1).and_then(|c| c.parse::<usize>().ok()).unwrap_or(f.meta.copies.len().saturating_sub(1));
            if copy >= f.meta.copies.len() {
                return fail("no such copy");
            }

            e.restore_autosave(f, copy).map_or_else(fail, ok)
        },
    );

    c.add("autosave_discard", "autosave_discard <n>", "drop autosave_found's document n's copies", |e, a| {
        let found = e.autosave_found();
        let Some(f) = a.first().and_then(|n| n.parse::<usize>().ok()).and_then(|n| found.get(n)) else { return fail("no such autosave") };
        wce_editor_core::autosave::discard(f);
        ok(format!("{}: copies discarded", f.meta.title))
    });

    c.add("undo", "undo [n]", "undo the last edit (or n edits) of the active document", |e, a| {
        if let Some(gesture) = e.open_gesture() {
            return fail(format!("not during {gesture}"));
        }

        let n = a.first().map_or(1, |x| atoi(x).max(1));
        let mut any = false;
        if let Some(d) = e.docs.active_mut() {
            for _ in 0..n {
                any = d.history_mut().undo() || any;
            }
        }

        if any { ok("") } else { fail("nothing to undo") }
    });

    c.add("redo", "redo [n]", "redo (n edits)", |e, a| {
        if let Some(gesture) = e.open_gesture() {
            return fail(format!("not during {gesture}"));
        }

        let n = a.first().map_or(1, |x| atoi(x).max(1));
        let mut any = false;
        if let Some(d) = e.docs.active_mut() {
            for _ in 0..n {
                any = d.history_mut().redo() || any;
            }
        }

        if any { ok("") } else { fail("nothing to redo") }
    });

    c.add("select", "select none | select [add] <item>...", "select items of the active document", |e, a| {
        let Some(doc) = e.docs.active().map(|d| d.id()) else { return fail("no document") };
        if a.first().is_some_and(|x| x == "none") {
            e.selection.clear();
            return ok("");
        }

        let add = a.first().is_some_and(|x| x == "add");
        if !add {
            e.selection.clear();
        }

        let items = &a[usize::from(add)..];
        if items.is_empty() {
            return fail("usage: select none | select [add] <item>...");
        }

        for x in items {
            let Some(item) = parse_u64(x) else { return fail(format!("bad item '{x}'")) };
            e.selection.add(SourceRef { doc, item });
        }

        ok("")
    });

    c.add("move", "move <item> dx dy dz", "move an item of the active document by a world-space offset (one undo entry)", |e, a| {
        let parsed =
            (a.len() >= 4).then(|| Some((parse_u64(&a[0])?, parse_float(&a[1])?, parse_float(&a[2])?, parse_float(&a[3])?))).flatten();
        let (Some(d), Some((item, x, y, z))) = (e.docs.active_mut(), parsed) else { return fail("usage: move <item> dx dy dz") };
        thread_local!(static GESTURE: std::cell::Cell<u64> = const { std::cell::Cell::new(1 << 40) });
        let gesture = GESTURE.with(|g| {
            g.set(g.get() + 1);
            g.get()
        });

        let r = SourceRef { doc: d.id(), item };
        d.transform_items(&[r], &translation(Float3::new(x, y, z)), gesture);
        d.history_mut().break_merge();
        ok("")
    });

    c.add("assert_selected", "assert_selected N", "test: N items are selected", |e, a| {
        let Some(n) = a.first().and_then(|x| parse_u64(x)) else { return fail("usage: assert_selected N") };
        let have = e.selection.items().len();
        if have as u64 == n { ok("") } else { fail(format!("selected {have}, expected {}", a[0])) }
    });

    c.add("assert_modified", "assert_modified 0|1 [document]", "test: the document (default the active one) is (not) modified", |e, a| {
        let d = resolve_doc(e, a.get(1).map_or("", String::as_str)).and_then(|id| e.docs.find(id));
        let (Some(d), Some(want)) = (d, a.first()) else { return fail("usage: assert_modified 0|1 [document] (needs a document)") };
        if d.modified() == (want == "1") { ok("") } else { fail(format!("modified is {}", if d.modified() { "1" } else { "0" })) }
    });

    c.add(
        "assert_history",
        "assert_history size position [document]",
        "test: the document's (default the active one's) undo stack has `size` entries, `position` applied",
        |e, a| {
            let want = (a.len() >= 2).then(|| Some((parse_u64(&a[0])?, parse_u64(&a[1])?))).flatten();
            let d = resolve_doc(e, a.get(2).map_or("", String::as_str)).and_then(|id| e.docs.find(id));
            let (Some(d), Some((s, p))) = (d, want) else { return fail("usage: assert_history size position [document]") };
            let h = d.history();
            if h.size() as u64 == s && h.position() as u64 == p {
                ok("")
            } else {
                fail(format!("history is {}/{}", h.size(), h.position()))
            }
        },
    );

    c.add("assert_documents", "assert_documents N", "test: N documents are open", |e, a| {
        let Some(n) = a.first().and_then(|x| parse_u64(x)) else { return fail("usage: assert_documents N") };
        let have = e.docs.order().len();
        if have as u64 == n { ok("") } else { fail(format!("documents: {have}")) }
    });

    c.add("cam", "cam yaw pitch dist [target_y]", "orbit camera, radians and metres (like weather_editor --cam)", |e, a| {
        let parsed = (a.len() >= 3).then(|| Some((parse_float(&a[0])?, parse_float(&a[1])?, parse_float(&a[2])?))).flatten();
        let Some((yaw, pitch, dist)) = parsed else { return fail("usage: cam yaw pitch dist [target_y]") };
        let ty = a.get(3).and_then(|x| parse_float(x)).unwrap_or(5.0);
        e.viewport.set_mode(CameraMode::Orbit);
        let t = e.viewport.camera().target;
        e.viewport.controller().set_orbit(yaw, pitch, dist, Float3::new(t.x, ty, t.z));
        ok("")
    });

    c.add(
        "cam_look",
        "cam_look <x> <y> <z> | cam_look eye_x eye_y eye_z target_x target_y target_z [fov_y]",
        "orbit camera: move its target (metres), keeping its angles and distance; or from an eye to a target, with a vertical field of view \
         (radians, 0.05 to 3), which stays until another is given or a map sets its own",
        |e, a| {
            let v: Vec<f32> = a.iter().filter_map(|x| parse_float(x)).collect();
            if v.len() != a.len() || !(v.len() == 3 || v.len() == 6 || v.len() == 7) {
                return fail("usage: cam_look x y z | cam_look eye_x eye_y eye_z target_x target_y target_z [fov_y]");
            }

            if v.get(6).is_some_and(|fov_y| !(0.05..=3.0).contains(fov_y)) {
                return fail("the field of view is in radians, 0.05 to 3");
            }

            e.viewport.set_mode(CameraMode::Orbit);
            if let Some(&fov_y) = v.get(6) {
                e.viewport.controller().lens_mut().fov_y = fov_y;
            }

            if v.len() == 3 {
                let cam = e.viewport.camera();
                let d = Float3::new(v[0], v[1], v[2]) - cam.target;
                e.viewport.controller().set_camera(&Camera { eye: cam.eye + d, target: cam.target + d, ..cam });
            } else {
                let cam = Camera { eye: Float3::new(v[0], v[1], v[2]), target: Float3::new(v[3], v[4], v[5]), ..e.viewport.camera() };
                e.viewport.controller().set_camera(&cam);
            }

            ok("")
        },
    );

    c.add(
        "cam_info",
        "cam_info",
        "test: log the camera, the first selected item's position and the active document's history (for repro scripts)",
        |e, _| {
            let c = e.viewport.camera();
            let mut s = format!(
                "camera eye {:.2} {:.2} {:.2} target {:.2} {:.2} {:.2} ",
                c.eye.x, c.eye.y, c.eye.z, c.target.x, c.target.y, c.target.z
            );
            s += &c.ortho_height.map_or_else(|| format!("fov_y {}", c.fov_y), |h| format!("height {h}"));
            if let Some((first, w)) = first_selected_transform(e) {
                s += &format!("; item {} at {:.3} {:.3} {:.3}", first.item, w.m[0][3], w.m[1][3], w.m[2][3]);
            }

            if let Some(d) = e.docs.active() {
                s += &format!("; history {}/{}", d.history().size(), d.history().position());
            }

            ok(s)
        },
    );

    c.add(
        "cam_top",
        "cam_top [centre] <x> <z> <height> [heading degrees | north]",
        "top-down camera (orthographic) over a point of the scene, or with `centre` over the battle's centre moved right by x and up by z in \
         the view; the view is <height> scene units high (5 to 20000), +z up unless turned clockwise by a heading, or with the map's north up",
        |e, a| {
            let Some(top) = TopView::parse(a, e.scene.battle_centre, e.viewport.north) else {
                return fail("usage: cam_top [centre] <x> <z> <height> [heading degrees | north]");
            };

            e.viewport.set_mode(CameraMode::TopDown);
            let cam = e.viewport.camera();
            let target = Float3::new(top.x, cam.target.y, top.z);
            e.viewport.controller().set_camera(&Camera {
                eye: target + Float3::new(0.0, 100.0, 0.0),
                target,
                up: Float3::new(top.heading.sin(), 0.0, top.heading.cos()),
                ortho_height: Some(top.height),
                ..cam
            });
            ok(format!("top-down over {:.1} {:.1}, {} units high, heading {:.1} degrees", top.x, top.z, top.height, top.heading.to_degrees()))
        },
    );

    c.add("cam_mark", "cam_mark", "test: remember the camera (see assert_cam_same)", |e, _| {
        e.cam_mark = Some(e.viewport.camera());
        ok("")
    });

    c.add(
        "assert_cam_same",
        "assert_cam_same",
        "test: the camera is where cam_mark left it (a gizmo drag must not orbit the view)",
        |e, _| {
            let c = e.viewport.camera();
            match e.cam_mark {
                Some(m) => {
                    let d = length(c.eye - m.eye) + length(c.target - m.target);
                    if d < 1e-4 { ok("") } else { fail(format!("the camera moved by {d:.6}")) }
                }

                None => fail("no cam_mark"),
            }
        },
    );

    c.add("assert_cam_moved", "assert_cam_moved", "test: the camera is not where cam_mark left it", |e, _| {
        let c = e.viewport.camera();
        match e.cam_mark {
            Some(m) if length(c.eye - m.eye) + length(c.target - m.target) > 1e-3 => ok(""),
            _ => fail("the camera did not move"),
        }
    });

    c.add(
        "camera",
        "camera total_war|top_down|walk|fly|orbit | ground|collisions|limits|edge on|off | smoothing <0..1> | clearance <m>",
        "the viewport camera's mode and options (each tool keeps its own); no argument: log them",
        |e, a| {
            const USAGE: &str =
                "usage: camera total_war|top_down|walk|fly|orbit | ground|collisions|limits|edge on|off | smoothing <0..1> | clearance <m>";
            let Some(which) = a.first() else {
                let o = e.viewport.camera_options;
                return ok(format!(
                    "{}: ground {} clearance {} collisions {} smoothing {} edge {}",
                    e.viewport.mode().key(),
                    o.respect_ground,
                    o.ground_clearance,
                    o.respect_collisions,
                    o.smoothing,
                    e.viewport.edge_scroll
                ));
            };
            if let Some(mode) = CameraMode::from_key(which) {
                e.viewport.set_mode(mode);
                e.sync_camera_settings();
                return ok("");
            }

            let on = match a.get(1).map(String::as_str) {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            };

            let value = a.get(1).and_then(|x| parse_float(x));
            let o = &mut e.viewport.camera_options;
            match (which.as_str(), on, value) {
                ("ground", Some(v), _) => o.respect_ground = v,
                ("collisions", Some(v), _) => o.respect_collisions = v,
                ("limits", Some(v), _) => o.game_limits = v,
                ("edge", Some(v), _) => e.viewport.edge_scroll = v,
                ("smoothing", _, Some(v)) => o.smoothing = v.clamp(0.0, 1.0),
                ("clearance", _, Some(v)) => o.ground_clearance = v.max(0.0),
                _ => return fail(USAGE),
            }

            e.sync_camera_settings();
            ok("")
        },
    );

    c.add(
        "coordinates",
        "coordinates global|local",
        "the coordinate system of the gizmo and the Inspector (the toolbar's Global / Local): the world's, or the selected item's parent's",
        |e, a| {
            match a.first().map(String::as_str) {
                Some("global") => e.viewport.local_coordinates = false,
                Some("local") => e.viewport.local_coordinates = true,
                _ => return fail("usage: coordinates global|local"),
            }

            ok("")
        },
    );

    c.add(
        "view_mode",
        "view_mode editor|game",
        "the viewport's view: the editor's (markers, polygons, gizmo) or the game's (as the game shows the scene)",
        |e, a| {
            match a.first().map(String::as_str) {
                Some("editor") => e.viewport.game_view = false,
                Some("game") => e.viewport.game_view = true,
                _ => return fail("usage: view_mode editor|game"),
            }

            ok("")
        },
    );

    c.add(
        "view_fog",
        "view_fog <0..1>",
        "the editor view's fog: the share of the weather's fog it draws (1: as the game does; the game view always has it)",
        |e, a| {
            let Some(k) = a.first().and_then(|v| v.parse::<f32>().ok()) else { return fail("usage: view_fog <0..1>") };
            e.viewport.fog = k.clamp(0.0, 1.0);
            ok(format!("editor view fog {:.2}", e.viewport.fog))
        },
    );

    c.add("gizmo_why", "gizmo_why", "why the selection shows no gizmo (or that it shows one)", |e, _| {
        ok(crate::viewport::gizmo_blocker(e).unwrap_or_else(|| "the gizmo shows".to_owned()))
    });

    c.add("focus", "focus", "frame the selection in the viewport", |e, _| {
        viewport::focus_selection(e);
        ok("")
    });

    c.add("gizmo", "gizmo off|translate|rotate|scale", "gizmo mode", |e, a| {
        let Some(mode) = a.first() else { return fail("usage: gizmo off|translate|rotate|scale") };
        e.viewport.gizmo = match mode.as_str() {
            "translate" => GizmoMode::Translate,
            "rotate" => GizmoMode::Rotate,
            "scale" => GizmoMode::Scale,
            _ => GizmoMode::Off,
        };

        ok("")
    });

    c.add(
        "gizmo_size",
        "gizmo_size [points]",
        "the gizmo's handles' length on screen, in points (kept in the settings); no argument: log it",
        |e, a| match a.first() {
            None => ok(format!("{} points", e.settings_ref().appearance.gizmo_size)),
            Some(x) => match x.parse::<f32>() {
                Ok(v) if v > 0.0 => {
                    e.set_gizmo_size(v);
                    ok("")
                }

                _ => fail("usage: gizmo_size [points]"),
            },
        },
    );

    c.add("grid", "grid on|off", "viewport grid", |e, a| {
        e.viewport.show_grid = a.first().is_some_and(|x| x == "on");
        ok("")
    });

    c.add(
        "compass",
        "compass [on|off]",
        "the compass at the top of the viewport; no argument: log the camera's heading (degrees from north, east 90)",
        |e, a| match a.first().map(String::as_str) {
            Some("on") | Some("off") => {
                e.viewport.show_compass = a[0] == "on";
                ok("")
            }

            Some(_) => fail("usage: compass [on|off]"),
            None => ok(crate::viewport::heading(&e.viewport.camera(), e.viewport.north)
                .map_or("looking straight down".to_owned(), |h| format!("heading {h:.1}"))),
        },
    );

    c.add(
        "cb",
        "cb <buffer> [variable]",
        "log a game constant buffer's variables as the last frame set them (floats; the values scripts/re/dump_cbs.py reads from the game)",
        |e, a| {
            let Some(name) = a.first() else { return fail("usage: cb <buffer> [variable]") };
            let Some(r) = e.renderer() else { return fail("no renderer") };
            let Some(b) = r.constant_buffers().buffers().find(|b| &b.name == name) else {
                return fail(format!("no constant buffer {name}"));
            };
            let mut lines = vec![];
            for (var, v) in &b.vars {
                if a.get(1).is_some_and(|w| w != var) {
                    continue;
                }

                let bytes = &b.cpu[(v.offset as usize).min(b.cpu.len())..((v.offset + v.size) as usize).min(b.cpu.len())];
                let vals = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| format!("{}", f32::from_le_bytes([c[0], c[1], c[2], c[3]])))
                    .collect::<Vec<_>>();
                lines.push(format!("{name}.{var} {}", vals.join(" ")));
            }

            ok(lines.join("\n"))
        },
    );

    c.add(
        "cb_dump",
        "cb_dump <file>",
        "write every game constant buffer's variables as the last frame set them to a file, a line each: buffer.variable values \
         (floats; for scripts/campaign_compare.py against a capture's constants)",
        |e, a| {
            let Some(path) = a.first() else { return fail("usage: cb_dump <file>") };
            let Some(r) = e.renderer() else { return fail("no renderer") };
            let mut out = String::new();
            let mut buffers: Vec<_> = r.constant_buffers().buffers().collect();
            buffers.sort_by(|x, y| x.name.cmp(&y.name));
            for b in buffers {
                let mut vars: Vec<_> = b.vars.iter().collect();
                vars.sort_by_key(|(_, v)| v.offset);
                for (var, v) in vars {
                    let bytes = &b.cpu[(v.offset as usize).min(b.cpu.len())..((v.offset + v.size) as usize).min(b.cpu.len())];
                    let vals: Vec<String> =
                        bytes.as_chunks::<4>().0.iter().map(|c| format!("{}", f32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect();
                    out += &format!("{}.{var} {}\n", b.name, vals.join(" "));
                }
            }
            match std::fs::write(path, out) {
                Ok(()) => ok(format!("constant buffers written to {path}")),
                Err(err) => fail(format!("{path}: {err}")),
            }
        },
    );

    c.add(
        "luma",
        "luma",
        "log the auto exposure's black and white points as the GPU last computed them (the game's: its 1x1 points target), and the whole target as read back",
        |e, _| {
            let Some(r) = e.renderer() else { return fail("no renderer") };
            ok(format!("luma black {} white {} (target {:?})", r.luma_black(), r.luma_white(), r.points_readback().0))
        },
    );

    c.add(
        "hdr_dump",
        "hdr_dump <file> [hdr|zw|g0|g1|g2]",
        "test: write a target of the last frame (`Renderer::read_target`; default the lit HDR image before the tone map): \"WCEHDR\", u32 \
         width and height (and with `zw` the bytes a texel, 4), then the texels row by row (HDR: RGBA half floats; zw, without \
         MSAA only: f32 z / w; g0 / g1 / g2, without MSAA only: the G-buffer's channels, RGBA8)",
        |e, a| {
            let Some(path) = a.first() else { return fail("usage: hdr_dump <file> [hdr|zw|g0|g1|g2]") };
            let which = a.get(1).map_or("hdr", String::as_str);
            let Some(r) = e.renderer() else { return fail("no renderer") };
            let Some((w, h, bytes, px)) = r.read_target(which) else { return fail(format!("no {which} target to read")) };
            let mut out = b"WCEHDR".to_vec();
            out.extend(w.to_le_bytes());
            out.extend(h.to_le_bytes());
            if which != "hdr" {
                out.extend(bytes.to_le_bytes());
            }
            out.extend(px);
            match std::fs::write(path, out) {
                Ok(()) => ok(format!("HDR image {w} x {h} written to {path}")),
                Err(err) => fail(format!("{path}: {err}")),
            }
        },
    );

    c.add("where", "where [x y | on | off]", "the camera's and the cursor's coordinates (scene and game units; map cell and height above the sea in a map context); x y: the ground under that pixel of the viewport image (or 50%); on / off: the readout in the viewport", |e, a| {
        match a.first().map(String::as_str) {
            Some("on") | Some("off") => {
                e.viewport.show_coords = a[0] == "on";
                return ok("");
            }

            Some(_) if a.len() == 2 => {
                let (w, h) = (e.viewport.width(), e.viewport.height());
                let (Some(x), Some(y)) = (pixel(&a[0], w), pixel(&a[1], h)) else { return fail("usage: where [x y | on | off]") };
                e.viewport.cursor_ground = e.viewport.ground_under(&e.scene, x, y);
            }

            Some(_) => return fail("usage: where [x y | on | off]"),
            None => {}
        }

        ok(e.viewport.coords_lines(&e.scene).join("\n"))
    });

    c.add(
        "window_focus",
        "window_focus <window>",
        "bring a window to the front (a docked one: its tab is selected), by its title",
        |e, a| {
            let Some(name) = a.first() else { return fail("usage: window_focus <window>") };
            e.pending_focus = Some(name.clone());
            ok("")
        },
    );

    c.add("panel", "panel <name> on|off", "show or hide a panel (viewport inspector assets log history commands)", |e, a| {
        if a.len() < 2 {
            return fail("usage: panel <name> on|off");
        }

        match panel_flag(e, &a[0]) {
            Some(f) => {
                *f = a[1] == "on";
                ok("")
            }

            None => fail(format!("no panel '{}'", a[0])),
        }
    });

    c.add("layout", "layout save|reset", "save or reset the active tool's dock layout", |e, a| {
        match a.first().map(String::as_str) {
            Some("save") => e.save_layout(),
            Some("reset") => e.reset_layout(),
            _ => return fail("usage: layout save|reset"),
        }

        ok("")
    });

    c.add("fix", "fix list | open <id> | apply <id> | remove <id>", "the Fixes menu: its window, or its work without it", |e, a| {
        match (a.first().map(String::as_str), a.get(1)) {
            (Some("list"), _) => ok(e.fix_names().join(" ")),
            (Some("open"), Some(id)) if e.open_fix(id) => ok(""),
            (Some("apply"), Some(id)) => e.run_fix(id, true).map_or_else(|why| fail(&why), |done| ok(&done)),
            (Some("remove"), Some(id)) => e.run_fix(id, false).map_or_else(|why| fail(&why), |done| ok(&done)),
            _ => fail("usage: fix list | open <id> | apply <id> | remove <id>"),
        }
    });

    c.add("shot", "shot <file.png>", "save the whole window after this frame (the app loop does it)", |e, a| {
        let Some(p) = a.first() else { return fail("usage: shot <file.png>") };
        e.pending_shot = Some(PathBuf::from(p));
        ok("")
    });

    c.add("capture", "capture WxH <file.png> [frames] [start seconds]", "render the scene offscreen (no window) and save a PNG; its clock from start seconds (default 0: what moves with time, as the sea's waves, where it is at that time of a game capture's `time_in_sec`)", |e, a| {
        if a.len() < 2 {
            return fail("usage: capture WxH <file.png> [frames] [start seconds]");
        }

        let w = atoi(&a[0]);
        let h = a[0].find('x').map_or(0, |x| atoi(&a[0][x + 1..]));
        let frames = a.get(2).map_or(20, |f| atoi(f).max(1));
        if w < 0 || h < 0 {
            return fail("capture failed");
        }

        let start = a.get(3).map_or(0.0, |s| atof(s).max(0.0));
        if viewport::capture(e, w as u32, h as u32, frames as u32, start, std::path::Path::new(&a[1])) { ok("") } else { fail("capture failed") }
    });

    c.add(
        "ground_pieces",
        "ground_pieces <x> <z>",
        "log the terrain entities over a point of the scene (scene units): the ground each gives there, as its own height by its vertical \
         scale, its offset and the LF map's height; its grid, step and rim, and whether it is drawn",
        |e, a| {
            let (Some(x), Some(z)) = (a.first().and_then(|v| parse_float(v)), a.get(1).and_then(|v| parse_float(v))) else {
                return fail("usage: ground_pieces <x> <z>");
            };
            let lines: Vec<String> = e
                .scene
                .entities()
                .iter()
                .filter_map(|ent| {
                    let Payload::Terrain(t) = &ent.payload else { return None };
                    let ground = t.ground_at(&ent.world, x, z)?;
                    let (scale, offset) = (ent.world.m[1][1], ent.world.m[1][3]);
                    let lf = t.lf.as_ref().map_or(0.0, |l| l.height_at(x, z));
                    let own = if scale == 0.0 { 0.0 } else { (ground - lf - offset) / scale };
                    Some(format!(
                        "entity {}: ground {ground:.3} = {own:.3} * {scale} + {offset:.3} + LF {lf:.3}; {} x {}, step {}, rim {}, {}",
                        ent.id,
                        t.nx,
                        t.nz,
                        t.step,
                        t.rim,
                        if e.scene.drawable(ent) { "drawn" } else { "hidden" }
                    ))
                })
                .collect();
            ok(if lines.is_empty() { "none".to_owned() } else { lines.join("\n") })
        },
    );

    c.add("pick_pixel", "pick_pixel x y", "log the entity under a viewport pixel (of the last frame)", |e, a| {
        if a.len() < 2 {
            return fail("usage: pick_pixel x y");
        }

        let id = viewport::pick(e, atoi(&a[0]), atoi(&a[1]));
        ok(e.scene
            .find(id)
            .map_or_else(|| "nothing".to_owned(), |ent| format!("entity {id} doc {} item {}", ent.source.doc, ent.source.item)))
    });

    c.add(
        "ground_dump",
        "ground_dump <file> <step px>",
        "write the drawn ground under a grid of the viewport's pixels in the game's coordinates, as `where` gives them (x z height a line; \
         the open tile and the map context), to check it against heights read in the game",
        |e, a| {
            let (Some(path), Some(step)) = (a.first(), a.get(1).and_then(|v| v.parse::<usize>().ok()).filter(|&s| s > 0)) else {
                return fail("usage: ground_dump <file> <step px>");
            };
            let units = e.scene.game_units;
            let (w, h) = (e.viewport.width() as i32, e.viewport.height() as i32);
            let mut out = match &e.viewport.battle_frame {
                Some(f) => format!("# scene origin {} {} {}, yaw {}, game units {units}\n", f.origin.x, f.origin.y, f.origin.z, f.yaw),
                None => format!("# scene origin 0 0 0, yaw 0, game units {units}\n"),
            };
            let Editor { viewport, scene, .. } = e;
            let mut n = 0;
            for y in (0..h).skip(step / 2).step_by(step) {
                for x in (0..w).skip(step / 2).step_by(step) {
                    if let Some(p) = viewport.ground_under(scene, x, y) {
                        let g = viewport.battle_frame.as_ref().map_or(p, |f| f.local(p)) * units;
                        out += &format!("{:.2} {:.2} {:.3}\n", g.x, g.z, g.y);
                        n += 1;
                    }
                }
            }

            match std::fs::write(path, out) {
                Ok(()) => ok(format!("{n} ground points written to {path}")),
                Err(err) => fail(format!("{path}: {err}")),
            }
        },
    );

    c.add(
        "read_pixel",
        "read_pixel <x> <y>",
        "log the last frame's targets (those of `hdr_dump`) at a pixel of the viewport image (or 50%)",
        |e, a| {
            let image = (e.viewport.width(), e.viewport.height());
            let (Some(x), Some(y)) = (a.first().and_then(|v| pixel(v, image.0)), a.get(1).and_then(|v| pixel(v, image.1))) else {
                return fail("usage: read_pixel <x> <y>");
            };

            let Some(r) = e.renderer() else { return fail("no renderer") };
            let at = u32::try_from(x).ok().zip(u32::try_from(y).ok());
            at.and_then(|at| r.read_pixel(at, image)).map_or_else(|| fail("outside the view, or no frame drawn yet"), ok)
        },
    );

    c.add("click", "click x y [ctrl]", "select what is under a viewport pixel, as a click would", |e, a| {
        if a.len() < 2 {
            return fail("usage: click x y [ctrl]");
        }

        let id = viewport::pick(e, atoi(&a[0]), atoi(&a[1]));
        let source = e.scene.find(id).map(|ent| ent.source);
        let ctrl = a.get(2).is_some_and(|x| x == "ctrl");
        match source {
            Some(s) if s.doc != 0 => {
                if ctrl {
                    e.selection.toggle(s);
                } else {
                    e.selection.set(s);
                }
            }

            _ => {
                if !ctrl {
                    e.selection.clear();
                }
            }
        }

        ok("")
    });

    c.add(
        "click_item",
        "click_item <item> [ctrl]",
        "click the viewport pixel where an item of the active document is (the centre of its models' bounds, else its pivot), as the mouse \
         would",
        |e, a| {
            let source = e.docs.active().zip(a.first().and_then(|x| parse_u64(x))).map(|(d, item)| SourceRef { doc: d.id(), item });
            let world = source.and_then(|s| e.docs.active().and_then(|d| d.item_transform(s)));
            let Some((source, world)) = source.zip(world) else {
                return fail("usage: click_item <item> [ctrl] (the item needs a transform)");
            };

            // The pivot sits at a building's foot, on the ground: which of the two a pick there finds depends on the GPU's depth.
            let ids = e.scene.entities_of(source);
            let p = viewport::entity_bounds(e, &ids)
                .map_or(Float3::new(world.m[0][3], world.m[1][3], world.m[2][3]), |(lo, hi)| (lo + hi) * 0.5);
            let vp = &e.viewport;
            let Some((px, py)) = vp.target().valid().then(|| Renderer::project(&vp.camera(), vp.width(), vp.height(), p)).flatten() else {
                return fail("the item is not in view");
            };

            let args = [(px as i32).to_string(), (py as i32).to_string(), a.get(1).cloned().unwrap_or_default()];
            CommandRegistry::run_args(e, "click", &args)
        },
    );

    c.add(
        "gizmo_drag", "gizmo_drag <x|y|z> <pixels> [steps] [hold]",
        "test: drag the translate handle of the first selected item along an axis of the gizmo (the world's, or its parent's in local coordinates)          with the scripted mouse (aimed from the projected axis tip, not guessed)",
        |e, a| {
            let selected = first_selected_transform(e);
            let parent = selected.filter(|_| e.viewport.local_coordinates).and_then(|(s, _)| e.docs.find(s.doc)?.item_parent_transform(s));
            let world = selected.map(|t| t.1);
            let (Some(world), true, true) = (world, a.len() >= 2, e.viewport.target().valid()) else {
                return fail("usage: gizmo_drag <x|y|z> <pixels> [steps] (something with a transform is selected)");
            };

            let axis = match a[0].as_str() {
                "x" => Float3::new(1.0, 0.0, 0.0),
                "y" => Float3::new(0.0, 1.0, 0.0),
                "z" => Float3::new(0.0, 0.0, 1.0),
                _ => return fail("axis must be x, y or z"),
            };

            // The parent's axis in local coordinates (its column).
            let axis = parent.map_or(axis, |p| {
                let c = if axis.x != 0.0 { 0 } else if axis.y != 0.0 { 1 } else { 2 };
                normalize(Float3::new(p.m[0][c], p.m[1][c], p.m[2][c]))
            });

            let vp = &e.viewport;
            let cam = vp.camera();
            let o = Float3::new(world.m[0][3], world.m[1][3], world.m[2][3]);
            let fwd = normalize(cam.target - cam.eye);
            let right = normalize(cross(Float3::new(0.0, 1.0, 0.0), fwd));
            let (Some((ox, oy)), Some((rx, ry))) = (vp.project(o), vp.project(o + right)) else { return fail("the item is not in view") };

            // ImGuizmo: the handle is `gizmo_clip` of the clip space (in units of half the viewport height) long, along the axis, from the
            // item's origin.
            let unit_px = (rx - ox).hypot(ry - oy).max(1e-3);
            let len = 0.5 * vp.gizmo_clip * vp.height() as f32 / unit_px;
            let (Some((tx, ty)), Some((hx, hy))) = (vp.project(o + axis * (len * 0.7)), vp.project(o + axis * len)) else {
                return fail("the handle is not in view");
            };

            let (dx, dy) = (hx - ox, hy - oy);
            let dl = dx.hypot(dy).max(1e-3);
            let px = atof(&a[1]) as f32;
            let (x0, y0) = (format!("{tx:.1}"), format!("{ty:.1}"));
            let (x1, y1) = (format!("{:.1}", tx + dx / dl * px), format!("{:.1}", ty + dy / dl * px));
            let steps = a.get(2).filter(|s| *s != "hold").cloned().unwrap_or_else(|| "10".to_owned());
            CommandRegistry::run_args(e, "mouse", &["move".to_owned(), x0.clone(), y0.clone()]);
            if a.iter().any(|s| s == "hold") {
                // The button stays down at the end (`mouse up` lets go): a script acts in the middle of the drag.
                CommandRegistry::run_args(e, "mouse", &["down".to_owned(), x0, y0]);
                return CommandRegistry::run_args(e, "mouse", &["move".to_owned(), x1, y1]);
            }

            CommandRegistry::run_args(e, "mouse", &["drag".to_owned(), x0, y0, x1, y1, steps])
        },
    );

    c.add(
        "assert_selected_item",
        "assert_selected_item <item>",
        "test: the first selected item of the active document is <item>",
        |e, a| {
            let Some(item) = a.first().and_then(|x| parse_u64(x)) else { return fail("usage: assert_selected_item <item>") };
            match e.selection.items().first() {
                None => fail("nothing is selected"),
                Some(s) if s.item == item => ok(""),
                Some(s) => fail(format!("selected item is {}", s.item)),
            }
        },
    );

    c.add(
        "mouse",
        "mouse move x y | click x y [left|right|middle] | drag x0 y0 x1 y1 [steps] [button] | down x y [button] | up [button] | wheel n | off",
        "drive the viewport with a scripted mouse (pixels of the viewport image), as the real one would; every step takes a rendered frame",
        mouse,
    );

    c.add(
        "shortcut", "shortcut <action id> [key 1 | -] [key 2 | -]",
        "an action's keys (Settings > Shortcuts): with the Settings window open, in its copy (Apply keeps them); else for this session. No keys: \
         log them",
        |e, a| {
            use crate::shortcuts::{self, Chord};
            let Some(id) = a.first() else { return fail("usage: shortcut <action id> [key 1 | -] [key 2 | -]") };
            let Some(action) = shortcuts::actions().into_iter().find(|x| x.id == id) else { return fail(format!("no action {id}")) };
            if a.len() == 1 {
                return ok(shortcuts::keys(id).iter().map(|k| k.map_or_else(|| "-".to_owned(), |c| c.text())).collect::<Vec<_>>().join(" "));
            }

            let mut keys = [None, None];
            for (slot, text) in a[1..].iter().take(2).enumerate() {
                if text != "-" {
                    let Some(k) = Chord::parse(text) else { return fail(format!("{text} is not a key")) };
                    keys[slot] = Some(k);
                }
            }

            match e.settings_window.draft.as_mut() {
                Some(d) => shortcuts::set_keys_in(&action, &mut d.shortcuts, keys),
                None => {
                    shortcuts::set_keys_in(&action, &mut e.settings().shortcuts, keys);
                    shortcuts::set_overrides(&e.settings_ref().shortcuts);
                }
            }

            ok("")
        },
    );

    c.add(
        "assert_shortcut_clashes",
        "assert_shortcut_clashes <n>",
        "test: the Settings window's copy (else the settings) has n shortcut clashes",
        |e, a| {
            let Some(n) = a.first().and_then(|n| n.parse::<usize>().ok()) else { return fail("usage: assert_shortcut_clashes <n>") };
            let table = e.settings_window.draft.as_ref().map_or_else(|| e.settings_ref().shortcuts.clone(), |d| d.shortcuts.clone());
            let found = crate::shortcuts::clashes(&table);
            if found.len() == n {
                ok("")
            } else {
                fail(format!(
                    "{} clashes: {}",
                    found.len(),
                    found.iter().map(|(x, y, k)| format!("{} / {} ({})", x.id, y.id, k.text())).collect::<Vec<_>>().join(", ")
                ))
            }
        },
    );

    c.add("type", "type <text>", "type text into the focused text field, as the keyboard would", |_, a| {
        let Some(text) = a.first() else { return fail("usage: type <text>") };
        gui::add_input_text(text);
        ok("").wait(2)
    });

    c.add(
        "hold_mods",
        "hold_mods [ctrl] [shift] [alt] | hold_mods off",
        "script: keep modifiers down (for a `mouse` drag) until changed",
        |e, a| {
            let mut held = [false; 3];
            for w in a {
                match w.to_lowercase().as_str() {
                    "ctrl" => held[0] = true,
                    "shift" => held[1] = true,
                    "alt" => held[2] = true,
                    "off" => {}
                    _ => return fail("usage: hold_mods [ctrl] [shift] [alt] | hold_mods off"),
                }
            }

            e.held_mods = held;
            ok("")
        },
    );

    c.add(
        "key",
        "key [Ctrl+][Shift+][Alt+]<A-Z|0-9|F1-F12|Delete|Escape|Enter|Space|Tab|Up|Down|Left|Right|PageUp|PageDown|MouseX1|MouseX2>",
        "press a key combination (held for two frames), as the keyboard would; or a side button of the mouse",
        |e, a| {
            let Some(combo) = a.first() else { return fail("usage: key Ctrl+1") };
            let mut rest = combo.as_str();
            let mut mods = vec![];
            loop {
                let l = rest.to_lowercase();
                if l.starts_with("ctrl+") {
                    mods.push(gui::MOD_CTRL);
                    rest = &rest[5..];
                } else if l.starts_with("shift+") {
                    mods.push(gui::MOD_SHIFT);
                    rest = &rest[6..];
                } else if l.starts_with("alt+") {
                    mods.push(gui::MOD_ALT);
                    rest = &rest[4..];
                } else {
                    break;
                }
            }

            let l = rest.to_lowercase();
            let b = rest.as_bytes();
            let key = if b.len() == 1 && b[0].is_ascii_digit() {
                Some(sys::ImGuiKey_0 + i32::from(b[0] - b'0'))
            } else if b.len() == 1 && b[0].is_ascii_alphabetic() {
                Some(sys::ImGuiKey_A + i32::from(b[0].to_ascii_uppercase() - b'A'))
            } else if l == "delete" {
                Some(sys::ImGuiKey_Delete)
            } else if l == "escape" {
                Some(sys::ImGuiKey_Escape)
            } else if l == "enter" || l == "return" {
                Some(sys::ImGuiKey_Enter)
            } else if l == "space" {
                Some(sys::ImGuiKey_Space)
            } else if l == "tab" {
                Some(sys::ImGuiKey_Tab)
            } else if l == "up" {
                Some(sys::ImGuiKey_UpArrow)
            } else if l == "down" {
                Some(sys::ImGuiKey_DownArrow)
            } else if l == "left" {
                Some(sys::ImGuiKey_LeftArrow)
            } else if l == "right" {
                Some(sys::ImGuiKey_RightArrow)
            } else if l == "pageup" {
                Some(sys::ImGuiKey_PageUp)
            } else if l == "pagedown" {
                Some(sys::ImGuiKey_PageDown)
            } else if l == "mousex1" {
                Some(gui::KEY_MOUSE_X1)
            } else if l == "mousex2" {
                Some(gui::KEY_MOUSE_X2)
            } else if b.len() >= 2 && (b[0] == b'F' || b[0] == b'f') {
                let n = atoi(&rest[1..]);
                if (1..=12).contains(&n) { Some(sys::ImGuiKey_F1 + n - 1) } else { None }
            } else {
                None
            };

            let Some(key) = key else { return fail(format!("unknown key '{rest}'")) };
            for m in mods {
                gui::add_key_event(m, true);
                e.test_keys.push((m, 3));
            }

            crate::shortcuts::send(key, true);
            e.test_keys.push((key, 3));
            ok("")
        },
    );

    c.add(
        "key_hold",
        "key_hold <Shift|Ctrl|Alt> <frames>",
        "test: hold a modifier for that many frames (a mouse drag meanwhile is a Shift + drag, ...)",
        |e, a| {
            let m = match a.first().map(|s| s.to_lowercase()).as_deref() {
                Some("shift") => gui::MOD_SHIFT,
                Some("ctrl") => gui::MOD_CTRL,
                Some("alt") => gui::MOD_ALT,
                _ => return fail("usage: key_hold <Shift|Ctrl|Alt> <frames>"),
            };
            let frames = a.get(1).and_then(|f| f.parse::<i32>().ok()).unwrap_or(30).max(1);
            gui::add_key_event(m, true);
            e.test_keys.push((m, frames));
            ok("")
        },
    );

    c.add(
        "gui_open_header",
        "gui_open_header <label>",
        "open a panel's collapsing header (its label, words joined by spaces) the next time it is drawn: for captures of its sections",
        |_, a| {
            if a.is_empty() {
                return fail("usage: gui_open_header <label>");
            }

            gui::open_header(&a.join(" "));
            ok("")
        },
    );

    c.add(
        "gui_close_header",
        "gui_close_header <label>",
        "close a panel's collapsing header (its label, words joined by spaces) the next time it is drawn: the sections under it in view for captures",
        |_, a| {
            if a.is_empty() {
                return fail("usage: gui_close_header <label>");
            }

            gui::close_header(&a.join(" "));
            ok("")
        },
    );

    c.add("show_panel", "show_panel <name>", "show a panel and bring it to the front of its tab group", |e, a| {
        let Some(name) = a.first() else { return fail("usage: show_panel <viewport|inspector|assets|log|history>") };
        // The Commands panel is the Log's command line now.
        let n = match name.to_lowercase() {
            n if n == "commands" => "log".to_owned(),
            n => n,
        };
        if let Some(i) = PANELS.iter().position(|p| *p == n) {
            *panel_flag(e, PANELS[i]).expect("a panel") = true;
            gui::set_window_focus(PANEL_TITLES[i]);
            return ok("");
        }

        // A panel of the active tool, by its title (Tile, Layers, Tiles, ...).
        if gui::window_exists(name) {
            gui::set_window_focus(name);
            return ok("");
        }

        fail(format!("no panel '{name}'"))
    });

    c.add(
        "settings", "settings open [page] | close | apply",
        "the Settings window: open it (on a copy of the settings) at a page (general, game, appearance, folders, a tool's id), close it without applying, or apply it",
        |e, a| {
        match a.first().map(String::as_str) {
            Some("open") => {
                if !e.settings_window_open() {
                    e.show_settings_window(true);
                }

                if let Some(page) = a.get(1)
                    && !e.show_settings_page(page)
                {
                    return fail(format!("no settings page '{page}'"));
                }
            }

            Some("close") => e.show_settings_window(false),
            Some("apply") if e.settings_window_open() => e.apply_settings_window(),
            Some("apply") => return fail("the Settings window is not open"),
            _ => return fail("usage: settings open [page] | close | apply"),
        }

        ok("")
    },
    );

    c.add(
        "check_updates",
        "check_updates",
        "Help > Update Manager: looks for a newer release and newer rpfm schemas on GitHub and shows the Update Manager",
        |e, _| {
            e.check_for_updates(true);
            ok("")
        },
    );

    c.add(
        "blender_addon",
        "blender_addon status | notice | ask | install",
        "the Total War add-on for Blender: the Blenders found and their add-on (none until looked for), the notice that offers it, its dialog, or the install the dialog starts",
        |e, a| match a.first().map(String::as_str) {
            Some("status") => {
                e.blender_addon_offered();
                ok(e.blender_text().unwrap_or_else(|| "busy".to_owned()))
            }

            Some("notice") => {
                e.blender_notice();
                ok("")
            }

            Some("ask") if e.ask_blender_addon() => ok(""),
            Some("install") if e.install_blender_addon_offered() => ok(""),
            Some("ask" | "install") => fail("no Blender without the add-on is known (blender_addon status looks for them)"),
            _ => fail("usage: blender_addon status | notice | ask | install"),
        },
    );

    c.add(
        "setup",
        "setup <game folder>",
        "what the first-run dialog's button does: store the game folder in the settings and mount",
        |e, a| {
            let Some(dir) = a.first() else { return fail("usage: setup <game folder>") };
            e.setup(dir).map_or_else(fail, ok)
        },
    );

    c.add("game", "game [key]", "switch to another game (the toolbar's game combo: the documents close, asking about unsaved ones); no key: the current game and the others", |e, a| {
        let Some(key) = a.first() else {
            let all = wce_vfs::GameProfile::ALL.iter().map(|g| g.key).collect::<Vec<_>>().join(", ");
            return ok(format!("{} ({all})", e.game().key));
        };

        e.switch_game(key).map(|()| format!("{} (mounted: {})", e.game().display_name, e.is_mounted())).map_or_else(fail, ok)
    });

    c.add("assert_mounted", "assert_mounted 0|1", "test: the game packs are (not) mounted", |e, a| {
        let want = a.first().is_none_or(|x| x != "0");
        let mounted = e.is_mounted();
        if mounted == want { ok("") } else { fail(if mounted { "mounted" } else { "not mounted" }) }
    });

    c.add("revert", "revert", "File > Revert > To saved: the active document as its file has it (the status line says how)", |e, _| {
        e.revert_active();
        let msg = e.status_text().to_owned();
        if e.status_is_error() { fail(msg) } else { ok(msg) }
    });

    c.add(
        "reload",
        "reload [save|discard]",
        "File > Reload: the active document closed and opened again from where it was opened (with unsaved changes: save or discard them)",
        |e, a| {
            e.replace_answer = match a.first().map(String::as_str) {
                Some("save") => Some(crate::editor::Answer::Save),
                Some("discard") => Some(crate::editor::Answer::Discard),
                Some(other) => return fail(format!("usage: reload [save|discard] (not {other})")),
                None => None,
            };
            e.reload_active();
            e.replace_answer = None;
            let msg = e.status_text().to_owned();
            if e.status_is_error() { fail(msg) } else { ok(msg) }
        },
    );

    c.add("remount", "remount", "read the packs again (after the team edited one) and rebuild the renderer", |e, _| {
        if !e.start() {
            return fail("mount failed");
        }

        e.activate_all_tools();
        ok(e.status_text().to_owned())
    });

    c.add("script", "script <file>", "run a script file", |e, a| {
        let Some(path) = a.first() else { return fail("usage: script <file>") };
        match read_script(path) {
            Ok(lines) => {
                e.script_lines.extend(lines);
                ok("")
            }

            Err(err) => fail(err),
        }
    });

    c.add("assert_log_errors", "assert_log_errors N", "test: the log holds N error entries", |_, a| {
        let n = log::count(LogLevel::Error);
        if a.first().is_none_or(|x| n as u64 == x.parse::<u64>().unwrap_or(0)) { ok("") } else { fail(format!("log has {n} errors")) }
    });
}

/// The `mouse` command. Positions are pixels, or "50%" of the viewport image's width (x) / height (y): the tests do not know the window size.
fn mouse(e: &mut Editor, a: &[String]) -> CommandResult {
    let (vw, vh) = (e.viewport.width() as f32, e.viewport.height() as f32);
    let num = |t: &str, axis: usize| -> Option<f32> {
        match t.strip_suffix('%') {
            Some(p) => p.parse::<f32>().ok().map(|v| v * 0.01 * if axis == 0 { vw } else { vh }),
            None => t.parse::<f32>().ok(),
        }
    };

    let xy = |at: usize| -> Option<(f32, f32)> { Some((num(a.get(at)?, 0)?, num(a.get(at + 1)?, 1)?)) };
    let button = |at: usize| match a.get(at).map(String::as_str) {
        Some("right") => 1,
        Some("middle") => 2,
        _ => 0,
    };

    let Some(verb) = a.first() else { return fail("usage: mouse move|click|drag|wheel|off ...") };
    // From the last state queued, not the last one played: a command that queues several (`gizmo_drag ... hold`) goes on from its own.
    let mut m = e.mouse_queue.back().copied().unwrap_or(e.mouse_cur);
    match verb.as_str() {
        "off" => {
            e.park_mouse();
            return ok("");
        }

        "wheel" => {
            if let Some(w) = a.get(1).and_then(|t| num(t, 0)) {
                m.wheel = w;
                e.queue_mouse(m);
                return ok("").wait(2);
            }
        }

        "move" => {
            if let Some((x, y)) = xy(1) {
                (m.x, m.y) = (x, y);
                e.queue_mouse(m);
                return ok("").wait(2);
            }
        }

        // A press that stays down until `up`, so a script can act in the middle of a drag (`move` drags with the button held).
        "down" => {
            if let Some((x, y)) = xy(1) {
                let b = button(3);
                (m.x, m.y) = (x, y);
                m.down[b] = false;
                e.queue_mouse(m);
                m.down[b] = true;
                e.queue_mouse(m);
                return ok("").wait(2 + 2);
            }
        }

        "up" => {
            m.down[button(1)] = false;
            e.queue_mouse(m);
            return ok("").wait(1 + 2);
        }

        "click" => {
            if let Some((x, y)) = xy(1) {
                let b = button(3);
                (m.x, m.y) = (x, y);
                for i in 0..4 {
                    m.down[b] = i == 1 || i == 2;
                    e.queue_mouse(m);
                }

                return ok("").wait(4 + 2);
            }
        }

        "drag" => {
            if let (Some((x0, y0)), Some((x1, y1))) = (xy(1), xy(3)) {
                let n = a.get(5).and_then(|t| num(t, 0)).unwrap_or(8.0).max(1.0);
                let b = button(6);
                (m.x, m.y) = (x0, y0);
                m.down[b] = false;
                e.queue_mouse(m);
                m.down[b] = true;
                e.queue_mouse(m);
                let mut frames = 2;
                for i in 1..=n as i32 {
                    m.x = x0 + (x1 - x0) * i as f32 / n;
                    m.y = y0 + (y1 - y0) * i as f32 / n;
                    e.queue_mouse(m);
                    frames += 1;
                }

                e.queue_mouse(m);
                m.down[b] = false;
                e.queue_mouse(m);
                frames += 2;
                return ok("").wait(frames + 2);
            }
        }

        _ => {}
    }

    fail("usage: mouse move x y | click x y [button] | drag x0 y0 x1 y1 [steps] [button] | down x y [button] | up [button] | wheel n | off")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(line: &str) -> Option<TopView> {
        let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        // The battle's centre at (100, 200), the map's north towards the scene's +x.
        TopView::parse(&words, [100.0, 200.0], [1.0, 0.0])
    }

    #[test]
    fn a_top_view_is_over_the_point_or_moved_from_the_battles_centre() {
        let view = |x, z, height, heading: f32| Some(TopView { x, z, height, heading: heading.to_radians() });
        assert_eq!(top("10 20 500"), view(10.0, 20.0, 500.0, 0.0));
        assert_eq!(top("10 20 500 45"), view(10.0, 20.0, 500.0, 45.0));
        assert_eq!(top("centre 10 20 500"), view(110.0, 220.0, 500.0, 0.0));

        // 10 to the map's east (the scene's -z) and 20 to its north (+x).
        let v = top("centre 10 20 500 north").unwrap();
        assert!((v.x - 120.0).abs() < 1e-3 && (v.z - 190.0).abs() < 1e-3, "{v:?}");
        assert!((v.heading.to_degrees() - 90.0).abs() < 1e-3);

        // The height the camera takes.
        assert_eq!((top("0 0 2").unwrap().height, top("0 0 50000").unwrap().height), (5.0, 20000.0));
    }

    #[test]
    fn a_top_view_refuses_what_it_would_not_use() {
        for line in ["", "10 20", "10 20 0", "10 20 -5", "10 20 nan", "inf 20 500", "10 20 500 45 north", "10 20 500 x", "centre 500"] {
            assert_eq!(top(line), None, "{line}");
        }
    }

    #[test]
    fn a_pixel_is_a_whole_number_or_a_percentage() {
        assert_eq!((pixel("10", 1000), pixel("50%", 1000), pixel("-5", 1000)), (Some(10), Some(500), Some(-5)));
        assert_eq!((pixel("abc", 1000), pixel("1.5", 1000), pixel("", 1000), pixel("nan%", 1000)), (None, None, None, None));
    }
}
