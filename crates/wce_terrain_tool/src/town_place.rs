//! A settlement's tile put on its campaign's battle map, on request (`attila::town_tiles` says which and where): the tile map painted, the
//! ground under it made level, and the tile it had taken away, as one step on the history; then, once the map's tiles are chosen again,
//! its battle areas generated, as another.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wce_editor::editor::Editor;
use wce_editor::pickers::Item;
use wce_editor::{gui, styled, theme};
use wce_scene::render_scene::DocumentId;
use wce_terrain::bca::plan::Scope;
use wce_terrain::cell_edit::CellStroke;
use wce_terrain::cells::CellLayer;
use wce_terrain::lf_edit::LfStroke;
use wce_terrain::paged::PagedU16;
use wce_terrain::{LayerRole, LfRole};
use wce_terrain_editor::MapDocument;
use wce_terrain_editor::cells::{CellStrokeCommand, StepsCommand};
use wce_terrain_editor::lf::LfStrokeCommand;
use wce_terrain_io::attila::battle_checks::{BESIDE, Change, Settlement};
use wce_terrain_io::attila::town_tiles::{Facing, Ground, Lie, Pick, Pieces, SIDE, Site, block, levelled, picks, suggest};
use wce_tile::battle_map::context::PlacedMap;

use super::TerrainTool;
use super::battle_towns::Spot;
use super::paint::BEDDING;
use crate::armies::Armies;
use crate::armies_ui::picker;

type Cell = (i32, i32);

/// Cells about a tile whose battle areas are made again with it.
const AROUND: i32 = 4;

/// The settlement whose tile is being chosen.
pub(crate) struct Chosen {
    pub(super) region: String,

    /// The tile it would have: the one it has, or the one suggested; none: not looked for yet.
    pick: Option<Pick>,

    /// Chosen by hand: kept while the map's tiles change.
    asked: bool,

    /// Why its tile could not be put.
    refused: Option<String>,
}

impl Chosen {
    pub(super) fn new(region: String) -> Self {
        Self { region, pick: None, asked: false, refused: None }
    }

    /// The map's tiles changed: a suggestion is made again.
    pub(super) fn look_again(&mut self) {
        if !self.asked {
            self.pick = None;
        }
        self.refused = None;
    }
}

/// A tile put, or taken away: its battle areas are made once the map's tiles are.
pub(crate) struct After {
    doc: DocumentId,

    /// The map's tiles before.
    placed: Arc<PlacedMap>,
    name: String,
    scope: Scope,
    asked: bool,
}

/// What is to be done for a settlement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Put,
    Move,
    Change,
    Remove,
}

impl Act {
    fn of(s: &Settlement, spot: &Spot) -> Self {
        match spot.tile {
            _ if s.change == Change::Gone => Self::Remove,
            None => Self::Put,
            Some(t) if s.change == Change::Moved && s.off(t) > BESIDE => Self::Move,
            Some(_) => Self::Change,
        }
    }
}

fn name(s: &Settlement) -> &str {
    if s.name.is_empty() { &s.region } else { &s.name }
}

/// The ground made level for a tile: to a port's height, to the river's bed, else to the middle one of the ground there. Coasts and rivers
/// around it keep theirs, but a town's own river. `step`: samples a cell.
fn level(field: &mut PagedU16, stroke: &mut LfStroke, site: &Site, step: i32, port: f64, plain: &dyn Fn(i32, i32) -> bool) {
    let r = block(site.at).map(|c| c * step);
    let (w, h) = (field.width() as i32, field.height() as i32);
    let to = if let Lie::Coast(_) = site.lie {
        port
    } else {
        let mid = |from: i32| from + SIDE / 2 * step;
        let [x0, y0, x1, y1] = match site.lie {
            Lie::River { south: true } => [mid(r[0]), r[1], mid(r[0]), r[3]],
            Lie::River { south: false } => [r[0], mid(r[1]), r[2], mid(r[1])],
            _ => r,
        };
        let all = (y0..=y1.min(h - 1)).flat_map(|y| (x0..=x1.min(w - 1)).map(move |x| (x, y)));
        let mut there: Vec<u16> = all.map(|(x, y)| field.at(x as u32, y as u32)).collect();
        there.sort_unstable();
        f64::from(there[there.len() / 2])
    };
    let past = 2 * step;
    for y in (r[1] - past).max(0)..=(r[3] + past).min(h - 1) {
        for x in (r[0] - past).max(0)..=(r[2] + past).min(w - 1) {
            let of = |v: i32, from: i32| f64::from(v - from) / f64::from(step);
            let k = levelled(of(x, r[0]), of(y, r[1]), site.lie);
            let on = (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y);
            let about = |v: i32| [(v - 1).div_euclid(step), v.div_euclid(step)];
            if k <= 0.0 || (!on && about(y).iter().any(|&cy| about(x).iter().any(|&cx| !plain(cx, cy)))) {
                continue;
            }

            let was = f64::from(field.at(x as u32, y as u32));
            stroke.set(field, x as u32, y as u32, (was + (to - was) * k).round().clamp(0.0, 65535.0) as u16);
        }
    }
}

/// The colour of a cell; black off the map.
fn colour_at(map: &CellLayer, c: Cell) -> [u8; 3] {
    let inside = c.0 >= 0 && c.1 >= 0 && c.0 < map.width() as i32 && c.1 < map.height() as i32;
    let v = if inside { map.colour(c.0 as u32, c.1 as u32) } else { [0; 4] };
    [v[0], v[1], v[2]]
}

/// The cells of these rectangles the fill found no tile for.
fn without_tiles(d: &MapDocument, scope: &Scope) -> usize {
    let Scope::Cells(rects) = scope else { return 0 };
    let cell = |m: &String| {
        let (x, y) = m.strip_prefix("Failed to find tile for point ")?.split_once('x')?;
        Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?))
    };
    let on = |c: &(f64, f64)| rects.iter().any(|r| c.0 >= r[0] && c.1 >= r[1] && c.0 < r[2] && c.1 < r[3]);
    d.fill_messages.iter().filter_map(cell).filter(on).count()
}

impl TerrainTool {
    fn town(&self, region: &str) -> Option<(usize, &Settlement, &Spot)> {
        self.battle_towns.shown().enumerate().find(|(_, (s, _))| s.region == region).map(|(i, (s, spot))| (i, s, spot))
    }

    /// The tile a settlement has, if one of its kind, else the one suggested.
    fn town_pick(&self, e: &Editor, region: &str) -> Option<Pick> {
        let d = e.docs.find_as::<MapDocument>(self.shown)?;
        let (i, s, spot) = self.town(region)?;
        let offered = || picks(&d.db, s.places.len() > 1);
        if let Some(p) = spot.pick.filter(|p| offered().contains(p)) {
            return Some(p);
        }

        let b = self.battle_towns.battles().filter(|b| i < b.settlements.len())?;
        let tiles: Vec<Option<Pick>> = self.battle_towns.shown().map(|(_, spot)| spot.pick).collect();
        let map = d.model()?.layer(&LayerRole::TileMap)?.get();
        let (size, plain) = ((map.width() as i32, map.height() as i32), d.db.plain_ground());
        let cell = |x: i32, y: i32| colour_at(map, (x, y));
        let taken = Pieces::of(&d.db, &d.placed, &cell).kept;
        let river = Ground::new(&d.db, size, &cell, &plain, &taken, 32).zip(s.place()).is_some_and(|(g, at)| g.on_river(at));
        suggest(&d.db, &b.settlements, tiles.get(..b.settlements.len())?, i, river)
    }

    /// Puts a settlement's tile (`pick`; none: its own or the suggested one) by its place, or takes a deleted one's away.
    ///
    /// # Errors
    ///
    /// There is no room, no coast for a port, or nothing to change.
    pub(crate) fn put_town(&mut self, e: &mut Editor, region: &str, pick: Option<Pick>) -> Result<String, String> {
        if self.refill.busy() || self.refill_wanted || self.battle_towns.after.is_some() {
            return Err("the map's tiles are being chosen again: wait for them".to_owned());
        }

        let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
        let border = self.areas.border(e, d).unwrap_or(32);
        let pick = pick.or_else(|| self.town_pick(e, region));
        // The port's height, of the land LF whichever the brush paints.
        let sea = std::mem::replace(&mut self.paint.sea, false);
        let port = BEDDING.iter().find(|h| h.name == "port").map_or(0.0, |h| self.raw_zero() + self.raw_of(f64::from(h.metres), false));
        self.paint.sea = sea;

        let (_, s, spot) = self.town(region).ok_or_else(|| format!("no settlement {region} on this map"))?;
        let (s, spot, act) = (s.clone(), spot.clone(), Act::of(s, spot));
        let d = e.docs.find_as_mut::<MapDocument>(self.shown).ok_or("no map shown")?;
        let kit = d.model().filter(|m| !m.built && m.lf(LfRole::Land).is_some());
        let layer = kit.and_then(|m| m.layers.iter().position(|(r, _)| *r == LayerRole::TileMap));
        let layer = layer.ok_or("this map is from the game's packs: open the kit's map to put tiles on it")?;
        let map = d.cell_layer(layer).ok_or("the map has no tile map")?;
        let size = (map.width() as i32, map.height() as i32);
        let plain = d.db.plain_ground();
        let old = spot.tile.map(|t| (t[0], t[1]));

        // The old tile's cells as they are once it is gone; the new one is put on that.
        let mut paint: HashMap<Cell, [u8; 3]> = HashMap::new();
        let there = |c: Cell| colour_at(map, c);
        let mut pieces = Pieces::of(&d.db, &d.placed, &|x, y| there((x, y)));
        if let Some(t) = spot.tile {
            pieces.kept.retain(|c| c.0 < t[0] || c.1 < t[1] || c.0 >= t[2] || c.1 >= t[3]);
        }

        // A tile with a river in the place of one without, or the other way round, needs another place.
        let river = |p: Option<Pick>| p.is_some_and(|p| p.has_river(&d.db));
        let act = if act == Act::Change && river(pick) != river(spot.pick) { Act::Move } else { act };
        let without = "the kit's tile database has no sea and coast";
        if let (Act::Move | Act::Remove, Some(at)) = (act, old) {
            paint = Ground::new(&d.db, size, &|x, y| there((x, y)), &plain, &pieces.kept, border).ok_or(without)?.cleared(at);
        }

        let cell = |x: i32, y: i32| paint.get(&(x, y)).copied().unwrap_or_else(|| there((x, y)));
        let (mut site, mut ground_river, mut trimmed) = (None, vec![], HashMap::new());
        if act != Act::Remove {
            let p = pick.ok_or("the kit has no settlement tile for it")?;
            let ground = Ground::new(&d.db, size, &cell, &plain, &pieces.kept, border).ok_or(without)?;
            let place = s.place().ok_or("the settlement has no place")?;
            let found = match old.filter(|_| act == Act::Change) {
                Some(_) if spot.pick == Some(p) => return Err(format!("{} has that tile already", name(&s))),
                Some(at) => Site { at, lie: ground.lie(at), covers: 0 },
                None if s.places.len() > 1 => ground.port(place)?,
                None => ground.town(place, river(Some(p)))?,
            };
            ground_river = ground.river.clone();
            trimmed = if act == Act::Change { HashMap::new() } else { ground.trimmed(&pieces.small, found.at) };
            site = Some((p, found));
        } else if old.is_none() {
            return Err(format!("{} has no tile left there", name(&s)));
        }

        let mut lf = LfStroke::default();
        let mut record = None;
        if let Some((_, at)) = site.as_ref().filter(|_| act != Act::Change) {
            let plain: HashSet<Cell> = {
                let r = block(at.at);
                let all = (r[1] - 3..r[3] + 3).flat_map(|y| (r[0] - 3..r[2] + 3).map(move |x| (x, y)));
                let own = |c: Cell| matches!(at.lie, Lie::River { .. }) && ground_river.contains(&cell(c.0, c.1));
                all.filter(|&c| plain.contains(&cell(c.0, c.1)) || own(c)).collect()
            };
            let field = d.lf_field_mut(LfRole::Land).ok_or("the map has no heights to edit")?;
            level(field, &mut lf, at, field.width() as i32 / size.0, port, &|x, y| plain.contains(&(x, y)));
            record = lf.finish(field);
        }

        paint.extend(trimmed);
        if let Some((p, at)) = &site {
            let r = block(at.at);
            let colour = p.colour(&d.db);
            paint.extend((r[1]..r[3]).flat_map(|y| (r[0]..r[2]).map(move |x| ((x, y), colour))));
        }

        let map = d.cell_layer_mut(layer).ok_or("the map has no tile map")?;
        let mut stroke = CellStroke::default();
        for (&(x, y), c) in &paint {
            let (x, y) = (i64::from(x), i64::from(y));
            stroke.paint_where(map, [x, y, x + 1, y + 1], [c[0], c[1], c[2], 255], |_, _| true);
        }

        let cells = stroke.finish(map);
        let what = match act {
            Act::Remove => format!("take {}'s battle tile away", name(&s)),
            _ => format!("put {}'s battle tile", name(&s)),
        };
        let mut steps: Vec<Box<dyn wce_editor_core::command::Command<_>>> = vec![];
        if let Some(record) = record {
            steps.push(Box::new(LfStrokeCommand { role: LfRole::Land, record: Arc::new(record), mirror: self.mirror.clone() }));
        }
        if let Some(record) = cells {
            let watch = d.cells.clone();
            steps.push(Box::new(CellStrokeCommand { layer, name: what.clone(), record: Arc::new(record), watch }));
        }
        if steps.is_empty() {
            return Err("that changes nothing".to_owned());
        }

        let corners = [site.as_ref().map(|s| s.1.at), old.filter(|_| act != Act::Change)];
        let around = |at: Cell| {
            let r = block(at);
            [r[0] - AROUND, r[1] - AROUND, r[2] + AROUND, r[3] + AROUND].map(f64::from)
        };
        let scope = Scope::Cells(corners.into_iter().flatten().map(around).collect());
        let after = After { doc: self.shown, placed: d.placed.clone(), name: name(&s).to_owned(), scope, asked: false };
        let said = match &site {
            Some((p, at)) => told(&s, &format!("{}, {}", p.tile_name(&d.db), p.size(&d.db)), at, act),
            None => format!("{}'s tile taken away; its ground stays level", name(&s)),
        };
        d.push_steps(StepsCommand { name: what, steps });
        self.battle_towns.after = Some(after);
        if let (Some((_, at)), Act::Put | Act::Move) = (&site, act) {
            self.look_at_cells(e, block(at.at).map(i64::from));
        }

        Ok(said)
    }

    /// The battle areas of a tile put, once the map's tiles are chosen again.
    pub(crate) fn follow_put_town(&mut self, e: &mut Editor) {
        let Some(a) = &self.battle_towns.after else { return };
        let Some(d) = e.docs.find_as::<MapDocument>(a.doc).filter(|_| a.doc == self.shown) else {
            self.battle_towns.after = None;
            return;
        };
        if !a.asked {
            if self.refill.busy() || self.refill_wanted || Arc::ptr_eq(&d.placed, &a.placed) {
                return;
            }

            let scope = a.scope.clone();
            let asked = self.plan_areas_of(e, scope);
            match (asked, &mut self.battle_towns.after) {
                (Ok(_), Some(a)) => a.asked = true,
                (Err(err), after) => {
                    *after = None;
                    e.status(&format!("battle catchment areas: {err}"), true);
                    return;
                }
                _ => return,
            }
        }

        let Some((scope, name)) = self.battle_towns.after.as_ref().map(|a| (a.scope.clone(), a.name.clone())) else { return };
        if let Some(said) = self.areas_of_cells(e, &scope) {
            self.battle_towns.after = None;
            let bare = e.docs.find_as::<MapDocument>(self.shown).map_or(0, |d| without_tiles(d, &scope));
            let bare = if bare > 0 {
                format!("; {bare} cells beside it take no tile as they are painted: see Check the map")
            } else {
                String::new()
            };
            Armies::say(e, said.map(|m| format!("{name}: {m}{bare}")).map_err(|m| format!("{name}: {m}{bare}")));
        }
    }

    /// [`Self::put_town`] waited for, its battle areas made (scripts): `tile` and `size` as the list names them, none for the suggested.
    pub(crate) fn put_town_now(&mut self, e: &mut Editor, region: &str, named: &[String]) -> Result<String, String> {
        self.battle_towns_told(e, &[], false)?;
        let pick = if let Some(tile) = named.first() {
            let d = e.docs.find_as::<MapDocument>(self.shown).ok_or("no map shown")?;
            let (_, s, _) = self.town(region).ok_or_else(|| format!("no settlement {region} on this map"))?;
            let size = named.get(1).map_or("minor", String::as_str);
            let all = picks(&d.db, s.places.len() > 1);
            Some(all.into_iter().find(|p| p.tile_name(&d.db) == tile && p.size(&d.db) == size).ok_or("no such tile for it")?)
        } else {
            None
        };

        let mut said = self.put_town(e, region, pick)?;
        let started = Instant::now();
        while self.battle_towns.after.is_some() {
            if started.elapsed() > Duration::from_secs(120) {
                return Err(format!("{said}; its battle areas are still being made"));
            }
            self.follow_cell_edits(e);
            self.follow_refill(e);
            self.follow_areas(e);
            self.follow_put_town(e);
            std::thread::sleep(Duration::from_millis(10));
        }

        self.follow_battle_towns(e);
        said += &format!("; {}", e.status_text());
        Ok(said)
    }

    /// The tile of the settlement picked in the list: which, and the button.
    pub(crate) fn draw_town_tile(&mut self, e: &mut Editor) {
        let Some(region) = self.battle_towns.chosen.as_ref().map(|c| c.region.clone()) else { return };
        if self.battle_towns.chosen.as_ref().is_some_and(|c| c.pick.is_none()) {
            let pick = self.town_pick(e, &region);
            if let Some(c) = &mut self.battle_towns.chosen {
                c.pick = pick;
            }
        }

        let Some((_, s, spot)) = self.town(&region) else {
            self.battle_towns.chosen = None;
            return;
        };
        let (act, has, port, title) = (Act::of(s, spot), spot.pick, s.places.len() > 1, name(s).to_owned());
        if act == Act::Remove && spot.tile.is_none() {
            return;
        }

        let Some(db) = e.docs.find_as::<MapDocument>(self.shown).filter(|d| d.model().is_some_and(|m| !m.built)).map(|d| d.db.clone())
        else {
            return;
        };
        let told = |p: Pick| format!("{}, {}", p.tile_name(&db), p.size(&db));
        gui::spacing();
        gui::push_id("town_tile");
        gui::text_wrapped(&title);
        let Some(c) = &mut self.battle_towns.chosen else { return gui::pop_id() };
        if act != Act::Remove {
            let shown = c.pick.map_or_else(|| "none for it".to_owned(), told);
            let suggested = has.is_none() && !c.asked;
            let tip = "The settlement's tile, and its size. Suggested as the map's other settlements have theirs: by the owner's people, \
                       a port or not, and a province's capital or not. In game the buildings choose the final size.";
            styled::row(if suggested { "Suggested" } else { "Tile" }, tip);
            let items = || {
                let item = |(k, p): (usize, Pick)| {
                    let river = if p.has_river(&db) { ", with a river" } else { "" };
                    Item { key: k.to_string(), name: told(p) + river }
                };
                picks(&db, port).into_iter().enumerate().map(item).collect()
            };
            if let Some(key) = picker(&mut self.battle_towns.filters, "town_tile_of", &shown, items, -1.0) {
                c.pick = key.parse().ok().and_then(|k: usize| picks(&db, port).get(k).copied());
                (c.asked, c.refused) = (true, None);
            }
        }

        let busy = self.refill.busy() || self.refill_wanted || self.battle_towns.after.is_some();
        let areas = "Its battle areas are generated after. Undo takes the areas back first, then the tile.";
        let (label, tip) = match act {
            Act::Put | Act::Move if port => (
                if act == Act::Put { "Put its battle tile here" } else { "Move its battle tile to the port" },
                format!("On the nearest straight coast to the port, facing the sea, with the ground brought to the ports' height. {areas}"),
            ),
            Act::Put => (
                "Put its battle tile here",
                format!("At the settlement, off rivers unless the tile has one through it, on ground made level. {areas}"),
            ),
            Act::Move => (
                "Move its battle tile to the town",
                format!("To the settlement's new place, on ground made level; the old place is painted as what is around it. {areas}"),
            ),
            Act::Change => ("Change its battle tile", format!("The chosen tile in the place of the one it has. {areas}")),
            Act::Remove => {
                ("Take its battle tile away", format!("Paints its cells as what is around them; the ground stays level. {areas}"))
            }
        };
        let pick = c.pick;
        let can = !busy && (act == Act::Remove || pick.is_some()) && (act != Act::Change || pick != has);
        if styled::wide_button(label, gui::content_region_avail().x, can, &tip) {
            let said = self.put_town(e, &region, pick);
            let refused = said.as_ref().err().cloned();
            match &mut self.battle_towns.chosen {
                Some(c) if refused.is_some() => c.refused = refused,
                c => *c = Some(Chosen::new(region)),
            }
            Armies::say(e, said);
        }

        if let Some(why) = self.battle_towns.chosen.as_ref().and_then(|c| c.refused.as_ref()) {
            gui::push_style_color(gui::COL_TEXT, theme::v4(theme::error()));
            gui::text_wrapped(why);
            gui::pop_style_color(1);
        }

        if self.battle_towns.after.is_some() {
            gui::spinner(gui::text_line_height() * 0.4, 2.0, theme::dim());
            gui::same_line();
            gui::text_disabled("Making its battle areas...");
        }

        gui::pop_id();
        gui::spacing();
    }
}

/// What was put, and where.
fn told(s: &Settlement, tile: &str, at: &Site, act: Act) -> String {
    let mid = (at.at.0 + SIDE / 2, at.at.1 + SIDE / 2);
    let mut out = format!("{}: {tile} at cell {}, {}", name(s), mid.0, mid.1);
    match at.lie {
        _ if act == Act::Change => {}
        Lie::Coast(f) => {
            let to = match f {
                Facing::North => "north",
                Facing::East => "east",
                Facing::South => "south",
                Facing::West => "west",
            };
            out += &format!(", facing the sea in the {to}");
        }
        Lie::River { .. } => out += ", on the river",
        Lie::Dry => {}
    }
    if at.covers > 0 {
        out += &format!("; it covers {} cells of roads or other linked tiles", at.covers);
    }
    out
}
