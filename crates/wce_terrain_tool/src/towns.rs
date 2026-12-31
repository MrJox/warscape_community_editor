//! A campaign map's towns moved on it: the selected settlement's town, port or slot goes from hex to hex with the gizmo, the hexes it would
//! take marked (`wce_terrain_io::attila::map_source::edits`). A move is one step of the map's history, with the characters of the start it
//! puts out of the way.

use wce_editor::editor::Editor;
use wce_editor::{gui, styled};
use wce_foundation::math::{Float3, Float4x4};
use wce_scene::render_scene::DocumentId;
use wce_terrain::campaign_characters::Place;
use wce_terrain::campaign_start::CampaignTables;
use wce_terrain::hex_grid::Grid;
use wce_terrain::map_hex::MapHex;
use wce_terrain_editor::MapDocument;
use wce_terrain_io::attila::map_source::edits::{self, Part};
use wce_terrain_io::attila::map_source::settlements::{Settlement, Slot};
use wce_terrain_io::attila::places::{Places, Standing};
use wce_tile_editor::tile_document::context::Frame;

use crate::armies::{Cell, Shown, frame_point};
use crate::settlements::Settlements;

/// The hexes marked for the towns.
#[derive(Default)]
pub struct Marks {
    /// What the gizmo moves.
    pub selected: Vec<Cell>,

    /// What it would take where it is dragged to; where it would not fit.
    pub planned: Vec<Cell>,
    pub refused: Option<Cell>,
}

/// The selected town as the map has it now.
struct OnMap {
    /// Of which state of which map's hexes.
    of: (DocumentId, u64, String),

    /// Its parts, with the hex each is moved by and its hexes.
    parts: Vec<(Part, Cell, Vec<Cell>)>,
}

struct Drag {
    /// Where the gizmo is, which goes with the mouse while the town goes from hex to hex.
    gizmo: Float4x4,

    /// The hex under it, and the hexes the part would take there.
    over: Option<(Cell, Result<Vec<Cell>, String>)>,
}

#[derive(Default)]
pub struct Towns {
    part: Option<Part>,

    /// The hex a click selected the settlement at: the part there is taken.
    pub clicked: Option<Cell>,
    on_map: Option<OnMap>,
    drag: Option<Drag>,

    /// Where the gizmo is when it isn't dragged.
    at: Option<Float3>,
}

fn grid(m: &MapHex) -> Grid {
    Grid { width: m.width, height: m.height }
}

fn cell(g: Grid, hex: usize) -> Cell {
    (g.column(hex), g.row(hex))
}

fn hex(g: Grid, (c, r): Cell) -> Result<usize, String> {
    (c < g.width && r < g.height).then(|| g.at(c, r)).ok_or_else(|| "off the map".to_owned())
}

pub fn part_name(part: Part) -> String {
    match part {
        Part::Town => "town".to_owned(),
        Part::Port => "port".to_owned(),
        Part::Slot(i) => format!("slot {}", i + 1),
    }
}

/// The parts of a town that can be moved. `stacked`: its slots all stand on the main one's hexes.
fn parts_of(town: &Settlement, stacked: bool) -> impl Iterator<Item = Part> {
    let port = (!town.port.hexes.is_empty()).then_some(Part::Port);
    let slots = if stacked { 1 } else { town.slots.len() };
    std::iter::once(Part::Town).chain(port).chain((1..slots).map(|i| Part::Slot(i - 1)))
}

/// The hexes a part covers: all of the town's but its port for the town.
fn hexes_of(town: &Settlement, part: Part) -> Vec<usize> {
    match part {
        Part::Town => town.slots.iter().flat_map(|s| s.hexes.iter().copied()).collect(),
        Part::Port => town.port.hexes.clone(),
        Part::Slot(i) => town.slots.get(i + 1).map(|s| s.hexes.clone()).unwrap_or_default(),
    }
}

fn on_map(d: &MapDocument, region: &str) -> Vec<(Part, Cell, Vec<Cell>)> {
    let Some((m, game)) = d.hexes().zip(d.game_map()) else { return vec![] };
    let Some(town) = edits::region_index(m, region).ok().and_then(|r| edits::town(m, r)) else { return vec![] };
    let cells = |hexes: Vec<usize>| hexes.into_iter().map(|h| cell(grid(m), h)).collect();
    parts_of(&town, game.is_stacked(region))
        .filter_map(|p| Some((p, cell(grid(m), edits::handle(&town, p)?), cells(hexes_of(&town, p)))))
        .collect()
}

/// The hexes a part would take on `to`.
fn plan(d: &MapDocument, region: &str, part: Part, to: Cell) -> Result<Vec<Cell>, String> {
    let (m, game) = d.hexes().zip(d.game_map()).ok_or("the map's towns are still being read")?;
    let mut after = MapHex::clone(m);
    let g = grid(m);
    edits::move_part(&mut after, region, part, hex(g, to)?, game.is_stacked(region))?;
    let town = edits::town(&after, edits::region_index(&after, region)?).ok_or("the town would be lost")?;
    Ok(hexes_of(&town, part).into_iter().map(|h| cell(g, h)).collect())
}

/// Puts those of the start who stand where a town's buildings go on the nearest free hexes. How many.
pub fn step_aside(
    t: &mut CampaignTables,
    shown: &Shown,
    places: &Places,
    region: &str,
    m: &MapHex,
    town: &Settlement,
) -> Result<usize, String> {
    let stands = |s: &Slot| s.positions.clone();
    let cells: Vec<Cell> = town.slots.iter().chain([&town.port]).flat_map(stands).map(|h| cell(grid(m), h)).collect();
    let after = places.with_town(region, &cells);
    let mut out = 0;
    for c in shown.characters.iter().filter(|c| c.alive && matches!(&c.place, Place::Cell(at) if cells.contains(at))) {
        let Place::Cell(at) = c.place else { continue };
        let standing = Standing::new(&t.characters(), &shown.settlements);
        let near = after.near(at, &c.id, &c.faction, c.force, &standing);
        t.place_character(&c.id, &near.unwrap_or(Place::OffMap))?;
        out += 1;
    }
    Ok(out)
}

impl Towns {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn chosen(&self) -> Option<&(Part, Cell, Vec<Cell>)> {
        let parts = &self.on_map.as_ref()?.parts;
        parts.iter().find(|p| Some(p.0) == self.part).or(parts.first())
    }

    /// Follows the selected settlement (`region`) and the map's hexes; `ground`: the drawn ground at a frame point.
    pub fn follow(
        &mut self,
        e: &Editor,
        doc: DocumentId,
        region: Option<&str>,
        places: Option<&Places>,
        frame: Option<&Frame>,
        ground: &dyn Fn(f64, f64) -> f32,
    ) {
        let d = e.docs.find_as::<MapDocument>(doc).filter(|d| d.hexes().is_some());
        let Some((d, region)) = d.zip(region) else {
            (self.on_map, self.drag, self.at) = (None, None, None);
            return;
        };
        let of = (doc, d.hexes_revision(), region.to_owned());
        if self.on_map.as_ref().is_none_or(|o| o.of != of) {
            if self.on_map.as_ref().is_none_or(|o| (o.of.0, &o.of.2) != (doc, &of.2)) {
                (self.part, self.drag) = (None, None);
            }
            self.on_map = Some(OnMap { of, parts: on_map(d, region) });
        }
        if let Some(clicked) = self.clicked.take()
            && let Some(o) = &self.on_map
        {
            let off = |c: Cell| c.0.abs_diff(clicked.0).pow(2) + c.1.abs_diff(clicked.1).pow(2);
            self.part = o.parts.iter().min_by_key(|p| off(p.1)).map(|p| p.0);
        }
        self.at = self.chosen().zip(places).zip(frame).map(|((part, places), frame)| {
            let (x, z) = frame_point(frame, places.grid().world, places.grid().centre(part.1));
            Float3::new(x as f32, ground(x, z).max(frame.sea_y()), z as f32)
        });
    }

    pub fn gizmo(&self) -> Option<Float4x4> {
        if let Some(d) = &self.drag {
            return Some(d.gizmo);
        }
        let at = self.at?;
        let mut m = Float4x4::IDENTITY;
        (m.m[0][3], m.m[1][3], m.m[2][3]) = (at.x, at.y, at.z);
        Some(m)
    }

    /// The gizmo was dragged to `at`, over `to`.
    pub fn gizmo_moved(&mut self, e: &Editor, doc: DocumentId, region: &str, at: &Float4x4, to: Option<Cell>) {
        let Some((part, stands, _)) = self.chosen().map(|p| (p.0, p.1, ())) else { return };
        let drag = self.drag.get_or_insert(Drag { gizmo: *at, over: None });
        drag.gizmo = *at;
        let Some(to) = to.filter(|to| drag.over.as_ref().is_none_or(|o| o.0 != *to)) else { return };
        if to == stands {
            drag.over = None;
        } else if let Some(d) = e.docs.find_as::<MapDocument>(doc) {
            drag.over = Some((to, plan(d, region, part, to)));
        }
    }

    pub fn marks(&self) -> Marks {
        let over = self.drag.as_ref().and_then(|d| d.over.as_ref());
        Marks {
            selected: self.chosen().map(|p| p.2.clone()).unwrap_or_default(),
            planned: over.and_then(|o| o.1.as_ref().ok()).cloned().unwrap_or_default(),
            refused: over.filter(|o| o.1.is_err()).map(|o| o.0),
        }
    }

    /// The choice of what the gizmo moves.
    pub fn draw(&mut self) {
        gui::separator_text("On the map");
        let Some(now) = self.chosen().map(|p| p.0) else {
            gui::text_disabled(if self.on_map.is_some() { "It has no town on the map" } else { "Reading the map's towns..." });
            return;
        };
        let parts: Vec<Part> = self.on_map.iter().flat_map(|o| o.parts.iter().map(|p| p.0)).collect();
        let row = styled::inspector_row(
            "Move",
            "What the gizmo moves, hex by hex. A town takes its slots along, not its port. A building needs its hex and the six around it \
            in its region, inland and free; a port on the shore, two of the six at sea. The town may not leave a way one hex wide beside it, nor cut its region in two",
        );
        let labels: Vec<String> = parts
            .iter()
            .map(|p| match p {
                Part::Town => "Town".to_owned(),
                Part::Port => "Port".to_owned(),
                Part::Slot(i) => format!("Slot {}", i + 1),
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        if let Some(i) = styled::segmented("town_part", &labels, parts.iter().position(|p| *p == now), row.width) {
            self.part = Some(parts[i]);
        }
        if let Some((_, Err(why))) = self.drag.as_ref().and_then(|d| d.over.as_ref()) {
            gui::text_wrapped(&format!("It can't stand there: {why}"));
        }
    }
}

impl Settlements {
    /// The gizmo's drag is over: the part is moved to the hex it was left on. What was done, when it was dragged.
    pub fn gizmo_let_go(&mut self, e: &mut Editor, doc: DocumentId, shown: &Shown, places: &Places) -> Option<Result<String, String>> {
        let part = self.towns.chosen()?.0;
        let (to, fits) = self.towns.drag.take()?.over?;
        let region = self.selected.clone()?;
        Some(fits.and_then(|_| self.move_part(e, doc, shown, places, &region, part, to)))
    }

    /// The parts of a region's town on the map, with the hex each stands on.
    pub fn parts_on_map(e: &Editor, doc: DocumentId, region: &str) -> Vec<(Part, Cell)> {
        e.docs.find_as::<MapDocument>(doc).map_or(vec![], |d| on_map(d, region).into_iter().map(|p| (p.0, p.1)).collect())
    }

    /// Moves a part of a region's town on the map, its building to `to`. Those of the start who stand where a building goes start beside it.
    pub fn move_part(
        &mut self,
        e: &mut Editor,
        doc: DocumentId,
        shown: &Shown,
        places: &Places,
        region: &str,
        part: Part,
        to: Cell,
    ) -> Result<String, String> {
        let name = self.lands(e, doc).region(region);
        let what = if part == Part::Town { name.clone() } else { format!("the {} of {name}", part_name(part)) };
        let d = e.docs.find_as_mut::<MapDocument>(doc).ok_or("no map shown")?;
        let stacked = d.game_map().is_some_and(|g| g.is_stacked(region));
        let (mut notes, turned_out, paved) = d.edit_land(&format!("move {what}"), |m, t| {
            let g = grid(m);
            let paved = |m: &MapHex| m.cells.iter().filter(|c| c.roads() != 0).count();
            let roads = paved(m);
            let said = edits::move_part(m, region, part, hex(g, to)?, stacked)?;
            let town = edits::town(m, edits::region_index(m, region)?).ok_or("the town would be lost")?;
            let out = step_aside(t, shown, places, region, m, &town)?;
            Ok((said.into_iter().collect::<Vec<_>>(), out, paved(m) - roads))
        })?;
        if turned_out > 0 {
            notes.push(format!("{turned_out} who stood there start beside it"));
        }
        if paved > 0 {
            notes.push(format!("{paved} hexes of road join it to the nearest one: Check the map says where to paint it"));
        }
        notes.insert(0, format!("{what} stands at hex {}, {}", to.0, to.1));
        Ok(notes.join("; "))
    }
}
