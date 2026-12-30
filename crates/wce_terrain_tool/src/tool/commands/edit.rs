//! The edits, the fill, the checks, the export and the launch.

use super::super::paint::{BEDDING, has_bedding};
use super::*;

/// A stroke of a script: dabs of a round, soft brush along a line of map cells, each of an amount (metres, or a share of the way).
struct Dabs<'a> {
    sea: bool,
    name: &'a str,
    radius: f64,
    amount: f64,
    from: (f64, f64),
    to: (f64, f64),

    /// How many; none: one every quarter radius.
    dabs: Option<usize>,
}

impl Dabs<'_> {
    fn paint(&self, t: &mut TerrainTool, e: &mut Editor) -> CommandResult {
        let role = if self.sea { LfRole::Sea } else { LfRole::Land };
        let Some(d) = e.docs.find_as::<MapDocument>(t.shown) else { return CommandResult::fail("no map shown") };
        let Some(field) = d.lf_field(role) else {
            return CommandResult::fail("the shown map has no such LF to paint (a map of the packs, or no sea LF)");
        };
        let per =
            (f64::from(field.width()) / f64::from(d.placed.width.max(1)), f64::from(field.height()) / f64::from(d.placed.height.max(1)));
        let [from, to] = [self.from, self.to].map(|c| (c.0 * per.0, c.1 * per.1));
        let near = |v: f64, n: u32| (v.round().max(0.0) as u32).min(n - 1);
        let there = f64::from(field.at(near(from.0, field.width()), near(from.1, field.height())));

        let was = std::mem::replace(&mut t.paint.sea, self.sea);
        let (raw, sample) = (t.raw_of(self.amount, self.sea), t.sample_metres());
        let (strength, op) = match self.name {
            "raise" => (1.0, LfOp::Raise(raw)),
            "lower" => (1.0, LfOp::Raise(-raw)),
            "smooth" => (self.amount, LfOp::Smooth),
            "flatten" => (self.amount, LfOp::Flatten(there)),
            "level" => (self.amount, LfOp::Level),
            "noise" => (1.0, LfOp::Noise { amount: raw, scale: 400.0 * f64::from(t.paint.across) / sample }),
            name => match BEDDING.iter().find(|h| h.name == name).filter(|_| !self.sea && has_bedding(d)) {
                Some(h) => (self.amount, LfOp::Flatten(t.raw_zero() + t.raw_of(f64::from(h.metres), false))),
                None => {
                    t.paint.sea = was;
                    return CommandResult::fail(format!("no such brush here: {}", self.name));
                }
            },
        };
        let radius = (self.radius / sample).max(1.0);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let n = self.dabs.unwrap_or_else(|| (dx.hypot(dy) / (radius * 0.25)).ceil() as usize + 1);
        let begun = t.begin_stroke(e);
        t.paint.sea = was;
        if !begun {
            return CommandResult::fail("no stroke");
        }

        for k in 0..n {
            let f = k as f64 / (n - 1).max(1) as f64;
            let (cx, cy) = (from.0 + dx * f, from.1 + dy * f);
            let brush = wce_tile::height_field::Brush { cx, cy, radius, strength, falloff: 1.0, ..Default::default() };
            t.dab(e, &LfBrush { brush, aspect: 1.0, rotation: 0.0 }, op);
        }

        let Some(bytes) = t.end_stroke(e) else { return CommandResult::fail("the stroke changed nothing") };
        let field = e.docs.find_as::<MapDocument>(t.shown).and_then(|d| d.lf_field(role));
        let sum: u64 = field.map_or(0, |f| f.to_vec().iter().map(|&v| u64::from(v)).sum());
        CommandResult::success(format!(
            "{} at sample ({:.0}, {:.0}): {n} dabs, the record keeps {} KB, the field's sum {sum}",
            self.name,
            to.0,
            to.1,
            bytes / 1024
        ))
    }
}

pub(super) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "terrain_paint",
        "terrain_paint [sea] <raise|lower|smooth|flatten|level|noise|beach|port|deep> <cell x> <cell y> <radius m> <amount m or strength> [dabs]",
        "the Terrain tool: one LF stroke of dabs at a map cell (flatten: to the height there; beach, port, deep: a battle map's flattened to the height the game keeps under those tiles), onto the history; `sea`: on the sea LF",
        |e, a| {
            let usage =
                "usage: terrain_paint [sea] <raise|lower|smooth|flatten|level|noise|beach|port|deep> <cell x> <cell y> <radius m> <amount m or strength> [dabs]";
            let sea = a.first().is_some_and(|v| v == "sea");
            let a = if sea { &a[1..] } else { a };
            let nums: Vec<f64> = a.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
            let (Some(name), [cx, cy, radius, amount, ..]) = (a.first(), &nums[..]) else { return CommandResult::fail(usage) };
            let dabs = nums.get(4).map_or(1, |&n| n.max(1.0) as usize);
            let path = Dabs { sea, name, radius: *radius, amount: *amount, from: (*cx, *cy), to: (*cx, *cy), dabs: Some(dabs) };
            with_terrain(e, |t, e| path.paint(t, e))
        },
    );

    c.add(
        "terrain_brush",
        "terrain_brush <raise|lower|smooth|flatten|level|noise|stamp|terrace|pinch> [radius m] [strength m/s] [sea|land] | off",
        "the Terrain tool: a sculpt brush on the left button (the Sculpt chip's), with its settings as they are or these",
        |e, a| {
            let usage =
                "usage: terrain_brush <raise|lower|smooth|flatten|level|noise|stamp|terrace|pinch> [radius m] [strength m/s] [sea|land] | off";
            let kind = a.first().and_then(|n| wce_tool_ui::SculptBrush::from_name(n));
            if kind.is_none() && a.first().is_none_or(|n| n != "off") {
                return CommandResult::fail(usage);
            }

            with_terrain(e, |t, e| {
                t.sculpt(e, kind);
                if kind.is_some() && !t.paint.on {
                    return CommandResult::fail("the shown map has no LF to paint (a map of the packs)");
                }

                let across = [t.paint.across, 1.0];
                let b = &mut t.brushes.brush;
                for ((v, set), across) in a.iter().skip(1).filter_map(|v| v.parse::<f32>().ok()).zip([&mut b.radius_m, &mut b.strength]).zip(across) {
                    *set = v / across;
                }
                if let Some(at) = a.iter().find(|v| *v == "sea" || *v == "land") {
                    t.paint.sea = at == "sea";
                }
                CommandResult::success("")
            })
        },
    );

    c.add(
        "terrain_stroke",
        "terrain_stroke <raise|lower|smooth|flatten|level|noise> <x0> <y0> <x1> <y1> <radius m> <amount m or strength>",
        "the Terrain tool: a land LF stroke along a line of map cells, a dab every quarter radius; reports the field's sum",
        |e, a| {
            let usage =
                "usage: terrain_stroke <raise|lower|smooth|flatten|level|noise> <x0> <y0> <x1> <y1> <radius m> <amount m or strength>";
            let nums: Vec<f64> = a.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
            let (Some(name), [x0, y0, x1, y1, radius, amount]) = (a.first(), &nums[..]) else { return CommandResult::fail(usage) };
            let path = Dabs { sea: false, name, radius: *radius, amount: *amount, from: (*x0, *y0), to: (*x1, *y1), dabs: None };
            with_terrain(e, |t, e| path.paint(t, e))
        },
    );

    c.add(
        "terrain_lf_patches",
        "terrain_lf_patches",
        "the Terrain tool: Terry's Apply Per-Tile LF Patches on the shown map (the custom-mesh tiles' lf_mask.tif into the land LF)",
        |e, _| {
            with_terrain(e, |t, e| match t.apply_lf_patches(e) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );

    c.add("terrain_cells", "terrain_cells <layer index | tile_map | climate | nogo | trees> thin <x> <y> <radius> <share> | brush <x> <y> <radius> <r> <g> <b> | rect <x0> <y0> <x1> <y1> <r> <g> <b> | fill <x> <y> <r> <g> <b>", "the Terrain tool: one cell stroke on a kit map's layer (its index, or its name as terrain_tiles has it; rect corners inclusive; thin: the trees alone, a share of a hundred), onto the history", |e, a| {
        let usage = "usage: terrain_cells <layer> thin <x> <y> <radius> <share> | brush <x> <y> <radius> <r> <g> <b> | rect <x0> <y0> <x1> <y1> <r> <g> <b> | fill <x> <y> <r> <g> <b>";
        let (Some(layer), Some(mode)) = (a.first().cloned(), a.get(1)) else { return CommandResult::fail(usage) };
        let n: Vec<i64> = a[2..].iter().filter_map(|v| v.parse().ok()).collect();
        let (mode, from, to, radius, colour) = match (mode.as_str(), &n[..]) {
            ("brush", [x, y, rad, r, g, b]) => (0, (*x, *y), (*x, *y), *rad, [*r, *g, *b]),
            ("rect", [x0, y0, x1, y1, r, g, b]) => (1, (*x0, *y0), (*x1, *y1), 0, [*r, *g, *b]),
            ("fill", [x, y, r, g, b]) => (2, (*x, *y), (*x, *y), 0, [*r, *g, *b]),
            ("thin", [x, y, rad, _]) => (4, (*x, *y), (*x, *y), *rad, [0; 3]),
            _ => return CommandResult::fail(usage),
        };

        with_terrain(e, |t, e| {
            // A layer by index or name.
            let model = e.docs.find_as::<MapDocument>(t.shown).and_then(|d| d.model());
            let Some(layer) = layer.parse::<usize>().ok().or_else(|| model.and_then(|m| m.layers.iter().position(|(r, _)| key(r) == layer))) else {
                return CommandResult::fail("no such layer on the shown map");
            };

            let saved = (t.cells.layer, t.cells.mode, t.cells.radius, t.cells.colour, t.cells.share);
            if mode == 4 {
                t.cells.share = (n[3] as f32).clamp(1.0, 100.0);
            }
            (t.cells.layer, t.cells.mode, t.cells.radius) = (layer, mode, radius as i32);
            t.cells.colour = [colour[0] as u8, colour[1] as u8, colour[2] as u8, 255];
            t.ready_cells();
            let shown = t.shown;
            let r = if t.cells.press(e, shown, from) {
                t.cells.drag(e, to);
                t.release_cells(e)
            } else {
                None
            };

            (t.cells.layer, t.cells.mode, t.cells.radius, t.cells.colour, t.cells.share) = saved;
            match r {
                Some(m) => CommandResult::success(m),
                None => CommandResult::fail("no cells changed (no kit map, no such layer, or outside it)"),
            }
        })
    });

    c.add(
        "terrain_nogo_new",
        "terrain_nogo_new",
        "the Terrain tool: a no-go map (nogo.dds) for a battle map without one, from its tiles",
        |e, _| {
            with_terrain(e, |t, e| match t.new_nogo(e) {
                Ok(said) => CommandResult::success(said),
                Err(err) => CommandResult::fail(err),
            })
        },
    );

    c.add(
        "terrain_brush_cells",
        "terrain_brush_cells brush|rect|fill|pick <radius> <r> <g> <b> [<degrees> | flat]",
        "the Terrain tool: the brush of the cells: its tool, radius and colour, on the tile map, and the slopes it is kept to",
        |e, a| {
            let mode = a.first().and_then(|m| ["brush", "rect", "fill", "pick"].iter().position(|k| k == m));
            let n: Vec<i32> = a.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
            let (Some(mode), [radius, r, g, b, slope @ ..]) = (mode, &n[..]) else {
                return CommandResult::fail("usage: terrain_brush_cells brush|rect|fill|pick <radius> <r> <g> <b> [<degrees> | flat]");
            };
            with_terrain(e, |t, e| {
                t.follow_page(e);
                if !t.set_tiles(e, Some(TilesBy::Layer(wce_terrain::LayerRole::TileMap))) {
                    return CommandResult::fail("the shown map has no tile map to paint");
                }
                (t.cells.mode, t.cells.radius) = (mode as i32, (*radius).clamp(0, 64));
                t.cells.colour = [*r as u8, *g as u8, *b as u8, 255];
                t.cells.slopes.on = !slope.is_empty();
                if let Some(from) = slope.first() {
                    t.cells.slopes.from = *from as f32;
                }
                CommandResult::success("")
            })
        },
    );

    c.add("terrain_placements", "terrain_placements count | select <x> <y> | place <x> <y> <tile> [variation] [degrees] | move <x> <y> | turn | remove | variation <k>", "the Terrain tool: a built map's placements (Rome 2's pack maps; cells; on the selected one; one step on the history each)", |e, a| {
        use crate::placements::{Mode, PlacementsPanel};
        let usage = "usage: terrain_placements count | select <x> <y> | place <x> <y> <tile> [variation] [degrees] | move <x> <y> | turn | remove | variation <k>";
        let num = |i: usize| a.get(i).and_then(|v| v.parse::<i64>().ok());
        with_terrain(e, |t, e| {
            let doc = t.shown;
            let at = num(1).zip(num(2));
            let click = |t: &mut TerrainTool, e: &mut Editor, mode: Mode, at: (i64, i64)| {
                let was = t.placements.mode;
                t.placements.mode = mode;
                let r = t.placements.click(e, doc, at);
                t.placements.mode = was;
                r
            };

            let selected = t.placements.selected.ok_or_else(|| "select a placement first".to_owned());
            let r = match (a.first().map(String::as_str), at) {
                (Some("count"), _) => e.docs.find_as::<MapDocument>(doc).and_then(|d| d.model()).and_then(|m| m.tile_list.as_ref())
                    .map(|l| format!("{} placements, {} tiles, bounds {:?}", l.get().placements.len(), l.get().names.len(), l.get().bounds))
                    .ok_or_else(|| "no placements to edit (a built map with a terrain.tile_list)".to_owned()),
                (Some("select"), Some(at)) => click(t, e, Mode::Select, at),
                (Some("move"), Some(at)) => click(t, e, Mode::Move, at),
                (Some("place"), Some(at)) if a.len() >= 4 => {
                    let v = num(4).unwrap_or(0) as i32;
                    let deg = num(5).unwrap_or(0) as i32;
                    t.placements.choose(&a[3], v, deg);
                    click(t, e, Mode::Place, at)
                }

                (Some("turn"), _) => selected.and_then(|i| PlacementsPanel::turn(e, doc, i)),
                (Some("remove"), _) => selected.and_then(|i| {
                    let r = PlacementsPanel::remove(e, doc, i);
                    if r.is_ok() {
                        t.placements.selected = None;
                    }
                    r
                }),
                (Some("variation"), _) => match (selected, num(1)) {
                    (Ok(i), Some(k)) => PlacementsPanel::set_variation(e, doc, i, k.clamp(0, 255) as u8),
                    (Err(err), _) => Err(err),
                    _ => Err(usage.to_owned()),
                },
                _ => Err(usage.to_owned()),
            };

            match r {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            }
        })
    });

    c.add(
        "terrain_explicit",
        "terrain_explicit add <x> <y> <tile or variation path> <degrees> | remove <i> | list",
        "the Terrain tool: the shown kit map's explicit tiles (one step on the history each)",
        |e, a| {
            let usage = "usage: terrain_explicit add <x> <y> <path> <degrees> | remove <i> | list";
            with_terrain(e, |t, e| {
                let shown = t.shown;
                match (a.first().map(String::as_str), &a.get(1..).unwrap_or_default()) {
                    (Some("add"), [x, y, path, deg]) => {
                        let (Ok(x), Ok(y), Ok(deg)) = (x.parse::<i64>(), y.parse::<i64>(), deg.parse::<i32>()) else {
                            return CommandResult::fail(usage);
                        };
                        t.explicit.choose(path, deg);
                        match t.explicit.place(e, shown, (x, y)) {
                            Ok(m) => CommandResult::success(m),
                            Err(err) => CommandResult::fail(err),
                        }
                    }

                    (Some("remove"), [i]) => match i.parse::<usize>() {
                        Ok(i) if crate::explicit_tiles::ExplicitPanel::remove(e, shown, i) => {
                            CommandResult::success(format!("explicit tile {i} removed"))
                        }
                        _ => CommandResult::fail("no such explicit tile"),
                    },

                    (Some("list"), []) => {
                        let d = e.docs.find_as::<MapDocument>(shown);
                        let lines: Vec<String> = d
                            .and_then(|d| d.model())
                            .and_then(|m| m.explicit.as_ref())
                            .map(|x| x.get().tiles().map(|t| format!("{},{},{},{}", t.x, t.y, t.path, t.rotation)).collect())
                            .unwrap_or_default();
                        CommandResult::success(format!("{} explicit tiles: {}", lines.len(), lines.join("; ")))
                    }

                    _ => CommandResult::fail(usage),
                }
            })
        },
    );

    c.add(
        "terrain_rules",
        "terrain_rules [show [<type>] | window | add|remove <type> <list> <name>... | set <type> <attribute> <value> | global <attribute> \
         <value> | zones <type> <category|none> | type <type> | complete | kit | own | undo | save | close]",
        "the Terrain tool: the battle area generator's rules, edited as in their window (save writes the projects' own file; complete adds \
         the map's settlement sets they don't name)",
        |e, a| {
            with_terrain(e, |t, e| match t.rules_command(e, a) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );
    c.add(
        "terrain_upgrades",
        "terrain_upgrades [show [all] | window [settlements|tiles|problems|missing] | town <region> [<subculture>] | problems | missing | \
         choose <layout> <subculture> <layout|none> | copy <subculture> | fill | change <region> \
         <subculture> <level> <people|culture> <tile> | drop <region> <subculture> <level> | fix [<line>] | target <line> <tile> | undo | \
         game | save | try <region> <subculture> <level> | seen [<tile> [off]] | close]",
        "the Terrain tool: the tile each settlement of the shown battle map's campaign is fought on, by who built it and its level \
         (tile_upgrades.xml), changed there (the projects' own copy is saved), and what is wrong with the file",
        |e, a| {
            with_terrain(e, |t, e| match t.upgrades_command(e, a) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );
    c.add(
        "terrain_beds",
        "terrain_beds [all|selected|near] | apply [<kind>...]",
        "the Terrain tool: the ground of a battle map that doesn't suit its tiles, listed; or put right for the kinds named (settlement, \
         port, beach, mouth, ford, crossing, lake, swamp; none: all), as one step",
        |e, a| {
            use crate::tool::areas::Ask;
            with_terrain(e, |t, e| {
                let r = match (a.first().map(String::as_str), a.len()) {
                    (None | Some("all"), 0 | 1) => t.plan_beds_now(e, Ask::All),
                    (Some("selected"), 1) => t.plan_beds_now(e, Ask::Selected),
                    (Some("near"), 1) => t.plan_beds_now(e, Ask::Near),
                    (Some("apply"), _) => t.beds_kinds(&a[1..]).and_then(|()| t.apply_beds(e)),
                    _ => Err("usage: terrain_beds [all|selected|near] | apply [<kind>...]".to_owned()),
                };
                match r {
                    Ok(m) => CommandResult::success(m),
                    Err(err) => CommandResult::fail(err),
                }
            })
        },
    );
    c.add("terrain_terry", "terrain_terry count | bca <x> <z> [type] | zones <id>... | prop <x> <z> <model> [scale] | vfx <x> <z> <effect> | ev <x> <z> <lighting> <inner> <outer> | generate | plan [selected|near] | protect <id>... | unprotect <id>... | points <id> <x> <z> ... | edit <id> | zone <x> <z> <x> <z> <x> <z> ... | delete <id> | duplicate <id> | look <id> | ground <id> | turn <id> <degrees> | scale <id> <by> | set <id> <component> <attr> <value> | move <id> <dx> <dz> | get <id>", "the Terrain tool: the shown kit map's .terry entities (metres from the map's centre, ids in hex; one step on the history each)", |e, a| {
        let usage = "usage: terrain_terry count | bca <x> <z> [type] | zones <id>... | prop <x> <z> <model> [scale] | vfx <x> <z> <effect> | ev <x> <z> <lighting> <inner> <outer> | generate | plan [selected|near] | protect <id>... | unprotect <id>... | points <id> <x> <z> ... | edit <id> | zone <x> <z> ... | delete <id> | duplicate <id> | look <id> | ground <id> | turn <id> <degrees> | scale <id> <by> | set <id> <component> <attr> <value> | move <id> <dx> <dz> | get <id>";
        let hex = |v: &String| u64::from_str_radix(v, 16).ok();
        let nums: Vec<f64> = a.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
        with_terrain(e, |t, e| {
            let doc = t.shown;
            let r = match (a.first().map(String::as_str), a.len()) {
                (Some("count"), 1) => {
                    let d = e.docs.find_as::<MapDocument>(doc);
                    Ok(d.and_then(|d| d.project()).map_or_else(|| "no .terry project".to_owned(), |p| {
                        let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                        for x in &p.entities {
                            *kinds.entry(p.kind(x).name()).or_default() += 1;
                        }

                        format!("{} entities: {kinds:?}", p.entities.len())
                    }))
                }

                (Some("bca"), 3 | 4) if nums.len() == 2 => {
                    t.give_rules(e);
                    crate::terry_view::new_bca(e, doc, [nums[0], nums[1]], a.get(3).map_or("land_normal", String::as_str))
                        .map(|m| format!("{m}: {:x}", e.selection.items().first().map_or(0, |s| s.item)))
                }
                (Some("zones"), 2..) => match a[1..].iter().map(hex).collect::<Option<Vec<u64>>>() {
                    Some(ids) => {
                        t.give_rules(e);
                        crate::tool::areas::zones(e, doc, &ids)
                    }
                    None => Err(usage.to_owned()),
                },
                (Some("prop"), 4 | 5) if a[1].parse::<f64>().is_ok() && a[2].parse::<f64>().is_ok() => {
                    let scale = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(1.0);
                    crate::terry_view::new_prop(e, doc, [nums[0], nums[1]], height(t, e, &nums), &a[3], scale, [0.0; 3])
                }

                (Some("vfx"), 4) if a[1].parse::<f64>().is_ok() && a[2].parse::<f64>().is_ok() => crate::terry_view::new_vfx(e, doc, [nums[0], nums[1]], height(t, e, &nums), &a[3], 1.0, [0.0; 3]),
                (Some("ev"), 6) if a[1].parse::<f64>().is_ok() && a[2].parse::<f64>().is_ok() => match (a[4].parse(), a[5].parse()) {
                    (Ok(i), Ok(o)) => crate::terry_view::new_environment_volume(e, doc, [nums[0], nums[1]], height(t, e, &nums), &a[3], [i, o]),
                    _ => Err(usage.to_owned()),
                },
                (Some("generate"), 1) => t.generate_areas_now(e),
                (Some("plan"), 1 | 2) => match a.get(1).map(String::as_str) {
                    None => t.plan_areas_now(e, crate::tool::areas::Ask::All),
                    Some("selected") => t.plan_areas_now(e, crate::tool::areas::Ask::Selected),
                    Some("near") => t.plan_areas_now(e, crate::tool::areas::Ask::Near),
                    Some(_) => Err(usage.to_owned()),
                },
                (Some(what @ ("protect" | "unprotect")), 2..) => match a[1..].iter().map(hex).collect::<Option<Vec<u64>>>() {
                    Some(ids) => crate::tool::areas::protect(e, doc, &ids, what == "protect"),
                    None => Err(usage.to_owned()),
                },
                (Some("edit"), 2) => hex(&a[1]).ok_or_else(|| usage.to_owned()).map(|id| {
                    crate::picked::select(e, doc, &[id]);
                    t.do_to_selected(e, crate::tool::scene_panel::Act::EditPoints);
                    "its points are edited in the viewport".to_owned()
                }),
                (Some("points"), n) if n >= 8 && n % 2 == 0 => match hex(&a[1]) {
                    Some(id) => {
                        let v: Vec<f64> = a[2..].iter().filter_map(|v| v.parse().ok()).collect();
                        let pts: Vec<[f64; 2]> = v.chunks(2).map(|c| [c[0], c[1]]).collect();
                        crate::terry_view::set_points(e, doc, id, &pts).map(|()| format!("{} points", pts.len()))
                    }

                    None => Err(usage.to_owned()),
                },
                (Some("zone"), n) if n >= 7 && nums.len() == n - 1 && nums.len().is_multiple_of(2) => {
                    let pts: Vec<[f64; 2]> = nums.chunks(2).map(|c| [c[0], c[1]]).collect();
                    crate::terry_view::new_zone(e, doc, &pts)
                }

                (Some("delete"), 2) => hex(&a[1]).ok_or_else(|| usage.to_owned()).and_then(|id| crate::terry_view::delete(e, doc, &[id])),
                (Some("duplicate"), 2) => hex(&a[1]).ok_or_else(|| usage.to_owned()).and_then(|id| crate::terry_view::duplicate(e, doc, &[id]).map(|c| format!("copied: {c:x?}"))),
                (Some("look"), 2) => hex(&a[1]).filter(|&id| e.docs.find_as::<MapDocument>(doc).and_then(|d| d.project()?.entity(id)).is_some()).ok_or_else(|| "no such entity".to_owned()).map(|id| {
                    crate::picked::select(e, doc, &[id]);
                    t.look_at = Some(id);
                    "selected, the camera on it".to_owned()
                }),
                (Some("ground"), 2) => hex(&a[1]).ok_or_else(|| usage.to_owned()).and_then(|id| {
                    let (view, d) = (&t.view, e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?);
                    Ok(format!("{} on the ground", d.stand_entities(&[id], &|x, z| view.ground_at(x, z))))
                }),
                (Some("turn"), 3) => match (hex(&a[1]), a[2].parse::<f64>(), e.docs.find_as_mut::<MapDocument>(doc)) {
                    (Some(id), Ok(degrees), Some(d)) => turn(d, wce_scene::render_scene::SourceRef { doc, item: id }, degrees),
                    _ => Err(usage.to_owned()),
                },
                (Some("scale"), 3) => match (hex(&a[1]), a[2].parse::<f32>(), e.docs.find_as_mut::<MapDocument>(doc)) {
                    (Some(id), Ok(by), Some(d)) => {
                        let src = wce_scene::render_scene::SourceRef { doc, item: id };
                        wce_editor_core::document::Document::scale_items(d, &[src], [by; 3], &wce_foundation::math::Float4x4::IDENTITY, 0x7e57_0003 ^ id);
                        Ok("scaled".to_owned())
                    }
                    _ => Err(usage.to_owned()),
                },
                (Some("set"), 5) => match (hex(&a[1]), e.docs.find_as_mut::<MapDocument>(doc)) {
                    (Some(id), Some(d)) => {
                        let before = d.project().and_then(|p| p.entity(id).and_then(|x| p.component(x, &a[2])).and_then(|c| p.doc.get(c, &a[3])));
                        match before {
                            Some(before) => {
                                let revision = d.terry_revision.clone();
                                d.push_terry(Box::new(wce_terrain_editor::terry::TerryAttrCommand { id, component: a[2].clone(), attr: a[3].clone(), before: before.clone(), after: a[4].clone(), key: 0, revision }));
                                Ok(format!("{}.{}: {before} -> {}", a[2], a[3], a[4]))
                            }

                            None => Err("no such entity, component or attribute".to_owned()),
                        }
                    }

                    _ => Err(usage.to_owned()),
                },

                (Some("move"), 4) => match (hex(&a[1]), a[2].parse::<f64>(), a[3].parse::<f64>(), e.docs.find_as_mut::<MapDocument>(doc)) {
                    (Some(id), Ok(dx), Ok(dz), Some(d)) => {
                        let mut m = wce_foundation::math::Float4x4::IDENTITY;
                        let u = d.terry_frame.unit;
                        (m.m[0][3], m.m[2][3]) = ((dx / u) as f32, (dz / u) as f32);
                        let src = wce_scene::render_scene::SourceRef { doc, item: id };
                        wce_editor_core::document::Document::transform_items(d, &[src], &m, 0x7e57_0001 ^ id);
                        let p = d.project().and_then(|p| p.entity(id).and_then(|x| p.local_position(x)));
                        Ok(format!("moved: {p:?}"))
                    }

                    _ => Err(usage.to_owned()),
                },

                (Some("get"), 2) => match (hex(&a[1]), e.docs.find_as::<MapDocument>(doc)) {
                    (Some(id), Some(d)) => d.project().and_then(|p| p.entity(id).map(|x| {
                        let w = p.world_position(id);
                        let line = p.polyline(x).map(|(pts, closed)| format!(" polyline {pts:?}{}", if closed { " closed" } else { "" })).unwrap_or_default();
                        format!("{} ({}) local {:?} world {w:?} children {:x?}{line}", x.name, p.kind(x).name(), p.local_position(x), x.children)
                    })).ok_or_else(|| "no such entity".to_owned()),

                    _ => Err(usage.to_owned()),
                },

                _ => Err(usage.to_owned()),
            };

            match r {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            }
        })
    });

    c.add(
        "terrain_battle_town_put",
        "terrain_battle_town_put <region> [<tile> [size]]",
        "the Terrain tool: a settlement's tile put on the shown battle map (the suggested one, or this), moved to its new place, or a \
         deleted one's taken away, with its battle areas; waited for",
        |e, a| {
            let Some(region) = a.first().cloned() else {
                return CommandResult::fail("usage: terrain_battle_town_put <region> [<tile> [size]]");
            };
            with_terrain(e, |t, e| match t.put_town_now(e, &region, &a[1..]) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );

    c.add(
        "terrain_battle_towns",
        "terrain_battle_towns [look] [words]",
        "the Terrain tool: the campaign's settlements on the shown battle map, waited for: those whose line has the words, or those the \
         project changed and those without a tile; look: the camera over the first",
        |e, a| {
            let look = a.first().is_some_and(|v| v == "look");
            with_terrain(e, |t, e| match t.battle_towns_told(e, &a[usize::from(look)..], look) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );

    c.add(
        "terrain_validate",
        "terrain_validate [all]",
        "the Terrain tool: the shown map's checks (the Export page's Check section), waited for: a count, then each finding; all: those of \
         the Assembly Kit's own map too",
        |e, a| {
            let all = a.first().is_some_and(|v| v == "all");
            let started = with_terrain(e, |t, e| match t.start_checks(e) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            });
            if !started.ok {
                return started;
            }

            loop {
                let r = with_terrain(e, |t, e| {
                    t.follow_checks(e);
                    if t.checks.busy() {
                        return CommandResult::success("");
                    }

                    let mut out = t.checks.said();
                    for f in t.checks.findings.iter().filter(|f| all || !f.own) {
                        out.push_str(&format!("\n{:?}{}: {}", f.severity, if f.own { " (the kit's own)" } else { "" }, f.text));
                    }

                    CommandResult::success(out)
                });
                if !r.ok || !r.message.is_empty() {
                    return r;
                }

                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        },
    );

    c.add(
        "terrain_refill_bob",
        "terrain_refill_bob",
        "the Terrain tool: fills the whole kit map with tiles as BOB does (an edit chooses only the tiles at it); terrain_refill_wait for it",
        |e, _| {
            with_terrain(e, |t, e| match t.refill_whole(e) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            })
        },
    );

    c.add(
        "terrain_refill_wait",
        "terrain_refill_wait [seconds]",
        "the Terrain tool: waits for the fill run again after a cell edit, and a put settlement's battle areas (scripts)",
        |e, a| {
            let limit = a.first().and_then(|v| v.parse::<f64>().ok()).unwrap_or(600.0);
            let started = std::time::Instant::now();
            loop {
                let busy = with_terrain(e, |t, e| {
                    t.follow_cell_edits(e);
                    t.follow_refill(e);
                    t.follow_areas(e);
                    t.follow_put_town(e);
                    let busy = t.refill.busy() || t.refill_wanted || t.battle_towns.after.is_some();
                    CommandResult::success(if busy { "busy" } else { "idle" })
                });

                if busy.message != "busy" {
                    let status = with_terrain(e, |t, _| CommandResult::success(t.status.clone()));
                    return CommandResult::success(format!("after {:.1} s: {}", started.elapsed().as_secs_f64(), status.message));
                }

                if started.elapsed().as_secs_f64() > limit {
                    return CommandResult::fail("the fill is still running");
                }

                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        },
    );

    c.add("terrain_export", "terrain_export [folder] [--wait]", "the Terrain tool: File > Export > Built files of the shown kit map, loose under the folder and as a pack (default: its last one, else the projects folder); --wait: until done", |e, a| {
        let out = a.iter().find(|v| *v != "--wait").map_or_else(|| e.export_dir(EXPORT_KEY), PathBuf::from);
        let started = with_terrain(e, |t, e| match t.start_export(e, out) {
            Ok(m) => CommandResult::success(m),
            Err(err) => CommandResult::fail(err),
        });

        if !started.ok || !a.iter().any(|v| v == "--wait") {
            return started;
        }

        loop {
            let r = with_terrain(e, |t, e| match t.follow_export(e) {
                Some(Ok(m)) => CommandResult::success(m),
                Some(Err(err)) => CommandResult::fail(err),
                None => CommandResult::success("busy"),
            });

            if !(r.ok && r.message == "busy") {
                return r;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });

    c.add("terrain_launch", "terrain_launch [<BCA id>] [--dry-run] [--ignore-movie-packs]", "the Terrain tool: Launch in game on the shown kit map at a battle catchment area (its id in hex; else the selected one, else the first), after an export when needed (waits for it)", |e, a| {
        let id = a.iter().find(|v| !v.starts_with("--")).and_then(|v| u64::from_str_radix(v, 16).ok());
        let (dry, ignore) = (a.iter().any(|v| v == "--dry-run"), a.iter().any(|v| v == "--ignore-movie-packs"));
        let r = with_terrain(e, |t, e| match t.launch_fixed(e, id, dry, ignore) {
            Ok(m) => CommandResult::success(m),
            Err(err) => CommandResult::fail(err),
        });

        launched(e, r)
    });

    c.add(
        "terrain_launch_dialog",
        "terrain_launch_dialog open [<BCA id>] | launch [--dry-run] [--ignore-movie-packs] | show | problems | close | <launch_dialog's other words>",
        "the Terrain tool: Launch in game...'s dialog at a battle catchment area (its id in hex; else the selected one, else the first): open \
         it on the area's last setup (else the preset), change it as the Tile tool's launch_dialog command does, launch it (waits for the \
         export) or close it",
        |e, a| {
            let r = with_terrain(e, |t, e| match t.launch_dialog_command(e, a) {
                Ok(m) => CommandResult::success(m),
                Err(err) => CommandResult::fail(err),
            });
            launched(e, r)
        },
    );
}

/// The end of a launch that waits for its export.
fn launched(e: &mut Editor, r: CommandResult) -> CommandResult {
    if !r.ok || !r.message.ends_with("(then the launch)") {
        return r;
    }

    loop {
        let r = with_terrain(e, |t, e| match t.follow_export(e) {
            Some(Ok(m)) => CommandResult::success(m),
            Some(Err(err)) => CommandResult::fail(err),
            None => CommandResult::success("busy"),
        });

        if !(r.ok && r.message == "busy") {
            return r;
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The `.terry` height of the ground drawn at the point a command names.
fn height(t: &TerrainTool, e: &Editor, at: &[f64]) -> Option<f64> {
    t.scene_height(e.docs.find_as::<MapDocument>(t.shown)?, at[0], at[1])
}

/// An entity turned about its upright, as the gizmo turns it.
fn turn(d: &mut MapDocument, item: wce_scene::render_scene::SourceRef, degrees: f64) -> Result<String, String> {
    use wce_editor_core::document::Document;
    use wce_foundation::math::Float4x4;
    let at = d.item_transform(item).ok_or("no such entity")?;
    let place = |x: f32, y: f32, z: f32| {
        let mut m = Float4x4::IDENTITY;
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (x, y, z);
        m
    };
    let (x, y, z) = (at.m[0][3], at.m[1][3], at.m[2][3]);
    let (s, c) = degrees.to_radians().sin_cos();
    let mut turn = Float4x4::IDENTITY;
    (turn.m[0][0], turn.m[0][2], turn.m[2][0], turn.m[2][2]) = (c as f32, s as f32, -s as f32, c as f32);
    d.transform_items(&[item], &(place(x, y, z) * turn * place(-x, -y, -z)), 0x7e57_0002 ^ item.item);
    d.history_mut().break_merge();
    Ok(format!(
        "turned: {:?}",
        d.project().and_then(|p| p.component(p.entity(item.item)?, "ECTransform").and_then(|c| p.doc.get(c, "rotation")))
    ))
}
