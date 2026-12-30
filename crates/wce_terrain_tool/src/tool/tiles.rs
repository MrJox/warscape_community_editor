//! The map's tiles and painted layers: a chip each in the viewport's mode strip, which gives the left button to its brush; its settings
//! are in the Inspector meanwhile, as a sculpt brush's are. The layers with a picture a season (the snow, the season masks) share a chip.

use wce_editor::chips::{begin_chip_popup_at, chip, end_chip_popup};
use wce_terrain::{LayerRole, MapModel};

use super::*;

/// What a chip of the tiles' gives the left button to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TilesBy {
    /// A layer painted by cell.
    Layer(LayerRole),

    /// The no-go map of a battle map that has none: it can be made.
    NewNoGo,

    /// Tiles put at a cell of their own.
    Place,

    /// The placements of a map that has only its built form (Rome 2's).
    Built,
}

/// A layer's icon and what it is.
fn about(role: &LayerRole) -> (&'static str, &'static str) {
    match role {
        LayerRole::TileMap => (icons::GRID_3X3, "The kinds of tile, by cell: the map is filled with tiles that fit"),
        LayerRole::Climate => (icons::SUN, "The climate of each place: its ground, its trees and its weather"),
        LayerRole::Culture => (icons::USERS, "Where each custom battle group of tile_upgrades.xml is used"),
        LayerRole::Snow(_) => (icons::SNOWFLAKE, "Where snow lies"),
        LayerRole::SeasonMask(_) => (icons::LEAF, "Where a season shows on the campaign's ground"),
        LayerRole::Layout => (icons::MAP, "The campaign layout's guide: it changes nothing in the game"),
        LayerRole::NoGo => (icons::BAN, "Where battles off the battle areas may be fought: on land, at sea, or not at all"),
        LayerRole::Trees => (icons::TREES, "The kinds of tree the campaign map is planted with, by hex"),
    }
}

/// The season of a layer that has a picture for each.
fn season(role: &LayerRole) -> Option<&str> {
    match role {
        LayerRole::Snow(s) | LayerRole::SeasonMask(s) => Some(match s.as_str() {
            "" => "All year",
            "sp" | "spring" => "Spring",
            "su" | "summer" => "Summer",
            "au" | "autumn" => "Autumn",
            "wi" | "winter" => "Winter",
            other => other,
        }),
        _ => None,
    }
}

/// A layer's chip: the seasons' ones share theirs.
fn family(role: &LayerRole) -> &'static str {
    match role {
        LayerRole::TileMap => "Tile map",
        LayerRole::Climate => "Climates",
        LayerRole::Culture => "Cultures",
        LayerRole::NoGo => "No-go map",
        LayerRole::Layout => "Layout",
        LayerRole::Trees => "Trees",
        LayerRole::Snow(_) => "Snow",
        LayerRole::SeasonMask(_) => "Season masks",
    }
}

/// The chips' order.
const FAMILIES: [&str; 8] = ["Tile map", "Climates", "Cultures", "No-go map", "Layout", "Trees", "Snow", "Season masks"];

fn title(role: &LayerRole) -> String {
    season(role).map_or_else(|| family(role).to_owned(), |s| format!("{}, {}", family(role), s.to_lowercase()))
}

/// A layer's name in the scripts.
pub(crate) fn key(role: &LayerRole) -> String {
    match role {
        LayerRole::TileMap => "tile_map".to_owned(),
        LayerRole::Climate => "climate".to_owned(),
        LayerRole::Culture => "culture".to_owned(),
        LayerRole::NoGo => "nogo".to_owned(),
        LayerRole::Layout => "layout".to_owned(),
        LayerRole::Trees => "trees".to_owned(),
        LayerRole::Snow(s) if s.is_empty() => "snow".to_owned(),
        LayerRole::Snow(s) => format!("snow_{s}"),
        LayerRole::SeasonMask(s) => format!("season_{s}"),
    }
}

const PLACE_TIP: &str = "Tiles put at a cell of their own, whatever is painted there";
const BUILT_TIP: &str = "The tiles of the map's built form, one by one";
const NEW_NOGO_TIP: &str = "This map has no no-go map yet: the game doesn't know where its open field and sea battles may be fought";

/// The layers of a map that can be painted.
fn painted_layers(m: &MapModel) -> Vec<LayerRole> {
    let can = !m.built || wce_terrain_io::built::painted(m);
    m.layers.iter().filter(|_| can).map(|l| l.0.clone()).collect()
}

/// A battle map that needs a no-go map and has none. (The settlements' own maps, 64 cells wide, are fought on whole.)
fn lacks_nogo(d: &MapDocument, m: &MapModel) -> bool {
    m.kind == MapKind::Battle && !m.built && d.placed.width > 64 && m.layer(&LayerRole::NoGo).is_none()
}

impl TerrainTool {
    /// The left button is this one's from now on (none: it selects). Whether the map has it.
    pub(crate) fn set_tiles(&mut self, e: &Editor, by: Option<TilesBy>) -> bool {
        self.set_page(self.page);
        let Some(by) = by else { return true };
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return false };
        let Some(m) = d.model() else { return false };
        match &by {
            TilesBy::Layer(role) => {
                let Some(k) = m.layers.iter().position(|l| l.0 == *role) else { return false };
                self.cells.set_layer(k, key(role));
                self.cells.on = true;
            }
            TilesBy::NewNoGo if !lacks_nogo(d, m) => return false,
            TilesBy::Place if m.built => return false,
            TilesBy::Built if !self.placements.has(d) => return false,
            TilesBy::Built => self.placements.mode = crate::placements::Mode::Select,
            TilesBy::NewNoGo | TilesBy::Place => {}
        }
        self.armies.on = false;
        self.tiles = Some(by);
        true
    }

    /// Nothing of the tiles' has the left button.
    pub(super) fn stop_tiles(&mut self) {
        self.tiles = None;
        (self.cells.on, self.explicit.placing) = (false, false);
        self.placements.mode = crate::placements::Mode::Off;
    }

    /// Per frame: a chip's mode ends when something else takes the button, and follows its layer when others come or go (Undo).
    pub(super) fn follow_tiles(&mut self, e: &Editor) {
        let Some(by) = self.tiles.clone() else { return };
        if self.others_take_the_button() {
            self.stop_tiles();
            self.armies.on = true;
            return;
        }
        let Some(m) = e.docs.find_as::<MapDocument>(self.shown).and_then(|d| d.model()) else { return self.set_page(self.page) };
        match by {
            TilesBy::Layer(role) => match m.layers.iter().position(|l| l.0 == role) {
                Some(k) if k != self.cells.layer => {
                    self.cells.layer = k;
                    self.cells.cells_changed();
                }
                Some(_) => {}
                None => self.set_page(self.page),
            },
            TilesBy::NewNoGo if m.layer(&LayerRole::NoGo).is_some() => {
                self.set_tiles(e, Some(TilesBy::Layer(LayerRole::NoGo)));
            }
            _ => {}
        }
    }

    /// What is made or placed that is no tile.
    pub(super) fn others_take_the_button(&self) -> bool {
        self.armies.placing || self.settlements.borders.on || self.settlements.making.placing || self.terry.claims_left_button()
    }

    /// The mode strip's chips of the layers and of the tiles placed one by one.
    pub(super) fn draw_tile_chips(&mut self, e: &mut Editor) {
        let Some(d) = e.docs.find_as::<MapDocument>(self.shown) else { return };
        let Some(m) = d.model() else { return };
        let (layers, nogo) = (painted_layers(m), lacks_nogo(d, m));
        let (place, built) = (!m.built, self.placements.has(d));
        if layers.is_empty() && !place && !built {
            return;
        }

        gui::separator();
        let mut picked = None;
        let mut one = |t: &Self, by: TilesBy, icon: &str, name: &str, tip: &str| {
            let on = t.tiles.as_ref() == Some(&by);
            let tip = format!("{name}: {tip}\nIts settings are in the Inspector; Esc goes back to selecting");
            if chip(on, icon, &format!("tiles{name}"), &tip) {
                picked = Some(by);
            }
        };
        let mut seasons = None;
        for name in FAMILIES {
            let of: Vec<&LayerRole> = layers.iter().filter(|r| family(r) == name).collect();
            match of[..] {
                [] if nogo && name == family(&LayerRole::NoGo) => {
                    one(self, TilesBy::NewNoGo, about(&LayerRole::NoGo).0, name, NEW_NOGO_TIP);
                }
                [] => {}
                [role] if season(role).is_none() => one(self, TilesBy::Layer(role.clone()), about(role).0, name, about(role).1),
                _ => seasons = self.season_chip_of(name, &of).or(seasons),
            }
        }
        if place {
            one(self, TilesBy::Place, icons::STAMP, "Place tiles", PLACE_TIP);
        }
        if built {
            one(self, TilesBy::Built, icons::STAMP, "Placements", BUILT_TIP);
        }

        let Some(by) = picked.or(seasons.map(TilesBy::Layer)) else { return };
        // (The one that is on: back to selecting.)
        let by = Some(by).filter(|by| self.tiles.as_ref() != Some(by));
        let on = by.is_some();
        if self.set_tiles(e, by) && on {
            e.pending_focus = Some("Inspector".to_owned());
        }
    }

    /// The chip of a layer with a picture for each season, which opens them to the right. The one picked.
    fn season_chip_of(&self, name: &str, of: &[&LayerRole]) -> Option<LayerRole> {
        let (icon, tip) = about(of[0]);
        let is_on = |r: &LayerRole| self.tiles == Some(TilesBy::Layer(r.clone()));
        let on = of.iter().find(|r| is_on(r));
        let now = on.and_then(|r| season(r)).map_or(String::new(), |s| format!(" ({})", s.to_lowercase()));
        let id = format!("tiles{name}");
        if chip(on.is_some(), icon, &id, &format!("{name}{now}: {tip}\nClick: its pictures, one for each season")) {
            gui::open_popup(&id);
        }

        let (lo, hi) = gui::item_rect();
        let mut picked = None;
        if begin_chip_popup_at(&id, gui::v2(hi.x + 6.0, lo.y), gui::v2(0.0, 0.0)) {
            gui::text_disabled(name);
            for r in of {
                if gui::selectable(&format!("{icon}  {}", season(r).unwrap_or(name)), is_on(r), 0) {
                    picked = Some((*r).clone());
                }
            }
            end_chip_popup();
        }
        picked
    }

    /// The Inspector of what a chip gave the button to. Whether one did.
    pub(super) fn inspect_tiles(&mut self, e: &mut Editor) -> bool {
        let Some(by) = self.tiles.clone() else { return false };
        let nogo = LayerRole::NoGo;
        let (icon, name, tip) = match &by {
            TilesBy::Layer(role) => (about(role).0, title(role), about(role).1),
            TilesBy::NewNoGo => (about(&nogo).0, title(&nogo), NEW_NOGO_TIP),
            TilesBy::Place => (icons::STAMP, "Place tiles".to_owned(), PLACE_TIP),
            TilesBy::Built => (icons::STAMP, "Placements".to_owned(), BUILT_TIP),
        };
        if styled::inspector_header(&format!("{icon}  {name}"), tip) {
            self.set_page(self.page);
            return true;
        }

        match by {
            TilesBy::Layer(role) => {
                if role == LayerRole::Trees {
                    self.draw_guessed_trees(e);
                }
                if self.cells.draw_section(e, self.shown)
                    && let Err(err) = self.refill_whole(e)
                {
                    e.status(&format!("Terrain: {err}"), true);
                }
                if role == LayerRole::Trees && self.cells.paints_kinds() {
                    self.draw_tree_kind(e);
                }
            }
            TilesBy::NewNoGo => {
                let tip = "Made from the map's tiles, to paint on: the sea for sea battles, none on settlements, mountains, lakes and rivers, \
                           land battles on the rest";
                gui::text_wrapped(tip);
                let width = gui::content_region_avail().x;
                if styled::primary_button(&format!("{}  New no-go map", icons::PLUS), width, true, "Makes nogo.dds (Undo takes it back)") {
                    match self.new_nogo(e) {
                        Ok(said) => e.status(&format!("Terrain: {said}"), false),
                        Err(err) => e.status(&format!("Terrain: {err}"), true),
                    }
                }
            }
            TilesBy::Place => {
                self.explicit.draw_section(e, self.shown);
                if let Some(cells) = self.explicit.look_at.take() {
                    self.look_at_cells(e, cells);
                }
            }
            TilesBy::Built => self.placements.draw_section(e, self.shown),
        }
        true
    }

    /// What the brush would take, at the cursor over the map.
    pub(super) fn draw_cells_told(&self, e: &Editor) {
        if !self.cells.on {
            return;
        }
        let told = crate::big_tiles::text(&self.big_tiles).unwrap_or_else(|| self.fill_told.clone());
        if !told.is_empty() && self.pointed_cell(e).is_some() {
            gui::set_tooltip(&told);
        }
    }
}
