//! What a battle map lacks for the battles fought on it (docs/plans/terrain_battle_finish.md, Phase 4): a campaign's settlement with no
//! place of its own, painted sizes the building levels don't change, ambushes on tiles without ambush deployment areas, battle catchment
//! areas (BCAs) that no longer stand on the tile that makes them, custom battles whose place has changed.
//!
//! **Where a campaign's battle is fought**: a place's share of the campaign world is its share of the battle map (x east, y north; the
//! battle map's cells go south). Attila's 186 settlements and the custom battles' places agree with it, and TDD's
//! (`settlement_battles_check`). A town with a port has one tile, at the port. Attila's tiles were painted a cell to a cell of the
//! campaign's tile map, which has 4 more rows in the south: the southernmost towns are up to 4 cells off their tile's middle.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use wce_game_lists::tile_upgrades::{self, UpgradeGroup};
use wce_terrain::bca::in_list;
use wce_terrain::bca::one::{Rules, placement};
use wce_terrain::bca::rules::{in_settlement, unnamed};
use wce_terrain::cells::CellLayer;
use wce_terrain::nogo::{Allowed, CELLS, blocked};
use wce_tile::battle_map::context::{MapPlacement, PlacedMap};
use wce_tile::battle_map::tile_db::TileDatabase;
use wce_vfs::files::Files;

use super::cities::{self, DisplayTables};
use super::start::CampaignSource;

/// The BCA types of a battle for a settlement.
const SETTLEMENT_AREAS: [&str; 4] = ["settlement_standard", "settlement_unfortified", "port_assault", "unfortified_port"];

/// The battles that need no BCA: the game's own custom ones of these types stand on none.
const NO_AREA: [&str; 2] = ["land_normal", "naval_normal"];

/// How far a settlement's tile may be from it, in cells: the shipped map's furthest is Constantinople's (14 from the town).
const FAR: f64 = 24.0;

/// How far from its tile a moved settlement may be, in cells, for the tile to be where it is.
pub const BESIDE: f64 = 4.0;

/// A battle catchment area of the map: its centre cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub name: String,
    pub kind: String,
    pub cell: (i32, i32),
}

/// When a settlement has walls. The game fights for one with walls on a `settlement_standard` area and for one without on a
/// `settlement_unfortified` one, the nearest there is (docs/re/battle_maps.md, "The area a settlement's battle is fought on").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walls {
    Always,
    Never,

    /// At some levels of its buildings.
    Sometimes,
}

/// What a project did to a campaign's settlement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Change {
    #[default]
    None,
    Made,
    Moved,

    /// Deleted: the battle map still has its tile and areas.
    Gone,
}

/// A campaign's settlement: its town and its port, if it has one, in the battle map's cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settlement {
    pub region: String,

    /// As the player reads it; none: not known.
    pub name: String,
    pub places: Vec<(f64, f64)>,
    pub change: Change,

    /// Where the game's campaign has it, when the project moved it.
    pub was: Option<(f64, f64)>,

    /// Its owner's subculture at the start; empty: it has no owner.
    pub people: String,

    /// Its region is its province's capital.
    pub capital: bool,

    /// Whether its buildings give it walls, which its battles' type depends on; none: its buildings aren't known.
    pub walls: Option<Walls>,

    /// The level of its main building at the start, and the highest its chain has.
    pub level: u32,
    pub top: u32,
}

impl Settlement {
    /// Where its battle is fought: at the port, when it has one.
    pub fn place(&self) -> Option<(f64, f64)> {
        self.places.last().copied()
    }

    /// How far it is from a tile (its cells: x0, y0, x1, y1), in cells; 0 on it.
    pub fn away(&self, tile: [i32; 4]) -> f64 {
        let r = tile.map(f64::from);
        let to = |&(x, y): &(f64, f64)| (r[0] - x).max(x - r[2]).max(0.0).hypot((r[1] - y).max(y - r[3]).max(0.0));
        self.places.iter().map(to).fold(f64::INFINITY, f64::min)
    }

    /// How far the place its battle is fought at ([`Self::place`]) is from a tile, in cells; 0 on it.
    pub fn off(&self, tile: [i32; 4]) -> f64 {
        Self { places: self.place().into_iter().collect(), ..Default::default() }.away(tile)
    }

    /// Its name and its region's key.
    pub fn told(&self) -> String {
        if self.name.is_empty() || self.name == self.region { self.region.clone() } else { format!("{} ({})", self.name, self.region) }
    }
}

/// A custom battle's place on the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub key: String,
    pub kind: String,
    pub cell: (i32, i32),
}

/// The battles fought on a battle map.
#[derive(Clone, Debug, Default)]
pub struct Battles {
    /// The campaign's map (`campaign_maps/<map>`); empty: no campaign has the battle map.
    pub campaign_map: String,
    pub settlements: Vec<Settlement>,

    /// Those a project deleted.
    pub gone: Vec<Settlement>,
    pub presets: Vec<Preset>,

    /// The subcultures, sorted by key.
    pub peoples: Vec<People>,
}

/// A subculture: whose people build a settlement chooses its tile (`town_upgrades`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct People {
    pub key: String,
    pub culture: String,

    /// As the player reads it, else its key.
    pub name: String,
}

/// The levels a settlement's main building goes to, when its chain is not known: the game's own chains'.
const TOP: u32 = 4;

/// Each building's level, and the highest of its chain.
fn building_levels(source: &CampaignSource) -> HashMap<String, (u32, u32)> {
    let rows = source.rows("building_levels_tables");
    let of = |r: &wce_vfs::db::Row| Some((r.get("level_name")?.clone(), r.get("chain")?.clone(), r.get("level")?.parse::<u32>().ok()?));
    let rows: Vec<(String, String, u32)> = rows.iter().filter_map(of).collect();
    let mut tops: HashMap<&str, u32> = HashMap::new();
    for (_, chain, level) in &rows {
        let top = tops.entry(chain).or_default();
        *top = (*top).max(*level);
    }
    rows.iter().map(|(name, chain, level)| (name.clone(), (*level, tops[chain.as_str()]))).collect()
}

/// When each building's chain gives walls: always, at some of its levels, or never (the effects of the bonus values `garrison_walls_15m`
/// and `garrison_walls_8m`, `GARRISON_RESIDENCE::has_walls`).
fn building_walls(source: &CampaignSource) -> HashMap<String, Walls> {
    let text = |r: &wce_vfs::db::Row, k: &str| r.get(k).cloned().unwrap_or_default();
    let effects: HashSet<String> = source
        .rows("effect_bonus_value_basic_junction_tables")
        .iter()
        .filter(|r| r.get("bonus_value_id").is_some_and(|b| b.starts_with("garrison_walls_")))
        .map(|r| text(r, "effect"))
        .collect();
    let walled: HashSet<String> = source
        .rows("building_effects_junction_tables")
        .iter()
        .filter(|r| effects.contains(&text(r, "effect")) && text(r, "value").parse::<f32>().is_ok_and(|v| v >= 1.0))
        .map(|r| text(r, "building"))
        .collect();

    let mut chains: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in &source.rows("building_levels_tables") {
        chains.entry(text(r, "chain")).or_default().push(text(r, "level_name"));
    }
    let of = |levels: Vec<String>| {
        let walls = match levels.iter().filter(|l| walled.contains(*l)).count() {
            0 => Walls::Never,
            n if n == levels.len() => Walls::Always,
            _ => Walls::Sometimes,
        };
        levels.into_iter().map(move |l| (l, walls))
    };
    chains.into_values().flat_map(of).collect()
}

/// The subcultures of the db, named.
fn peoples(source: &CampaignSource, tables: &DisplayTables) -> Vec<People> {
    const NAME: &str = "cultures_subcultures_name_";
    let names = wce_vfs::db::loc_texts(source.files.as_ref(), &[NAME]).remove(NAME).unwrap_or_default();
    let mut out: Vec<People> = tables
        .culture
        .iter()
        .map(|(key, culture)| {
            let name = names.get(key).filter(|n| !n.trim().is_empty()).unwrap_or(key);
            People { key: key.clone(), culture: culture.clone(), name: name.clone() }
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

impl Battles {
    /// The battles of the campaigns whose battle map is `map` (`terrain/battles/<map>`), `size` cells: none for a map no campaign has.
    ///
    /// # Errors
    ///
    /// The campaign's files can't be read.
    pub fn read(source: &CampaignSource, map: &str, size: (u32, u32)) -> Result<Self, String> {
        let folder = format!("terrain/battles/{map}");
        let rows = source.rows("campaign_map_playable_areas_tables");
        let is_ours = |f: &String| f.replace('\\', "/").trim_matches('/').eq_ignore_ascii_case(&folder);
        // A mod may point the game's own campaigns at its map as well: the one of the map's name first.
        let ours = || rows.iter().filter(|r| r.get("terrain_folder").is_some_and(is_ours));
        let named = |r: &&wce_vfs::db::Row| r.get("mapname").is_some_and(|n| n.eq_ignore_ascii_case(map));
        let Some(row) = ours().find(named).or_else(|| ours().next()) else { return Ok(Self::default()) };
        let index = row.get("index").cloned().unwrap_or_default();
        let number = |r: &wce_vfs::db::Row, k: &str| r.get(k).and_then(|v| v.parse::<f64>().ok());
        let mut presets: Vec<Preset> = source
            .rows("campaign_battle_presets_tables")
            .iter()
            .filter(|r| r.get("campaign_map") == Some(&index))
            .filter_map(|r| {
                let (x, y) = (number(r, "coord_x")?, number(r, "coord_y")?);
                let cell = ((x * f64::from(size.0)) as i32, (y * f64::from(size.1)) as i32);
                Some(Preset { key: r.get("key")?.clone(), kind: r.get("battle_type")?.clone(), cell })
            })
            .collect();
        presets.sort_by(|a, b| a.key.cmp(&b.key));

        let name = row.get("mapname").ok_or("campaign_map_playable_areas_tables: no mapname")?;
        let start = source.start(name)?;
        let tables = DisplayTables::read(source);
        let found = cities::read(&source.map_file(name, "map_data.esf")?, &start.startpos, &tables)?;
        let world = found.grid.world;
        let mut settlements: BTreeMap<&str, Vec<(f64, f64)>> = BTreeMap::new();
        for s in found.slots.iter().filter(|s| s.index == 0 || (s.index == 1 && s.kind.contains("port"))) {
            let at = (s.world.0 / world.0 * f64::from(size.0), (1.0 - s.world.1 / world.1) * f64::from(size.1));
            settlements.entry(&s.region).or_default().push(at);
        }

        let main: HashMap<&str, &str> =
            found.slots.iter().filter(|s| s.index == 0).filter_map(|s| Some((s.region.as_str(), s.building.as_deref()?))).collect();
        let levels = building_levels(source);
        let gives = building_walls(source);
        let mut walls: HashMap<&str, Walls> = HashMap::new();
        for s in &found.slots {
            let Some(&of) = s.building.as_ref().and_then(|b| gives.get(b)) else { continue };
            let has = walls.entry(&s.region).or_insert(of);
            *has = match (*has, of) {
                (Walls::Always, _) | (_, Walls::Always) => Walls::Always,
                (Walls::Never, Walls::Never) => Walls::Never,
                _ => Walls::Sometimes,
            };
        }
        let settlements = settlements.into_iter().map(|(r, places)| {
            let (level, top) = main.get(r).and_then(|b| levels.get(*b)).copied().filter(|l| l.1 > 0).unwrap_or((0, TOP));
            Settlement {
                region: r.to_owned(),
                places,
                people: found.owners.get(r).and_then(|f| tables.subculture.get(f)).cloned().unwrap_or_default(),
                capital: if found.capitals.is_empty() { tables.is_capital(r, main.get(r).copied()) } else { found.capitals.contains(r) },
                walls: walls.get(r).copied(),
                level,
                top,
                ..Default::default()
            }
        });
        let settlements = settlements.collect();
        let peoples = peoples(source, &tables);
        Ok(Self { campaign_map: name.clone(), settlements, presets, peoples, ..Default::default() })
    }

    /// These, a project's, with what it changed of the game's (`game`).
    #[must_use]
    pub fn changed_from(mut self, game: &Self) -> Self {
        let was: HashMap<&str, &Settlement> = game.settlements.iter().map(|s| (s.region.as_str(), s)).collect();
        // A hex of the campaign is wider than a cell: less is rounding.
        let same = |a: &Settlement, b: &Settlement| {
            a.places.len() == b.places.len() && a.places.iter().zip(&b.places).all(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) < 0.5)
        };
        for s in &mut self.settlements {
            s.change = match was.get(s.region.as_str()) {
                None => Change::Made,
                Some(old) if same(s, old) => Change::None,
                Some(old) => {
                    s.was = old.place();
                    Change::Moved
                }
            };
        }

        let left: HashSet<&str> = self.settlements.iter().map(|s| s.region.as_str()).collect();
        let gone = game.settlements.iter().filter(|s| !left.contains(s.region.as_str()));
        self.gone = gone.map(|s| Settlement { change: Change::Gone, ..s.clone() }).collect();
        self
    }

    /// Gives each settlement the name of its region.
    pub fn name(&mut self, of: impl Fn(&str) -> String) {
        for s in self.settlements.iter_mut().chain(&mut self.gone) {
            s.name = of(&s.region);
        }
    }

    /// Each settlement's tile on a battle map, none for one that has none of its own; then those the deleted ones left.
    pub fn tiles<'p>(&self, placed: &'p PlacedMap) -> Vec<Option<&'p MapPlacement>> {
        let tiles = settlement_tiles(placed);
        let mut out = paired(&self.settlements, &tiles);
        let taken: HashSet<(i32, i32)> = out.iter().flatten().map(|t| (t.x, t.y)).collect();
        let free: Vec<&MapPlacement> = tiles.into_iter().filter(|t| !taken.contains(&(t.x, t.y))).collect();
        out.extend(paired(&self.gone, &free));
        out
    }
}

/// The settlements' tiles of a map.
fn settlement_tiles(placed: &PlacedMap) -> Vec<&MapPlacement> {
    // A tile's placements share its location's text, which is looked at once.
    let mut known: HashMap<*const u8, bool> = HashMap::new();
    let mut last = (std::ptr::null(), false);
    let mut settlement = |p: &MapPlacement| {
        let text = p.location.as_ptr();
        if last.0 != text {
            last = (text, *known.entry(text).or_insert_with(|| in_settlement(&p.location)));
        }
        last.1
    };
    placed.placements.iter().filter(|p| settlement(p)).collect()
}

/// Each settlement with its tile: the closest pairs first, a tile for one settlement alone. One moved far has the tile left where it was.
fn paired<'p>(settlements: &[Settlement], tiles: &[&'p MapPlacement]) -> Vec<Option<&'p MapPlacement>> {
    let mut out = closest(settlements, tiles);
    let free: Vec<&MapPlacement> = tiles.iter().copied().filter(|t| !out.iter().flatten().any(|o| (o.x, o.y) == (t.x, t.y))).collect();
    let before = |(s, has): (&Settlement, &Option<_>)| Settlement {
        places: s.was.filter(|_| has.is_none()).into_iter().collect(),
        ..Default::default()
    };
    let old: Vec<Settlement> = settlements.iter().zip(&out).map(before).collect();
    for (o, was) in out.iter_mut().zip(closest(&old, &free)) {
        *o = o.or(was);
    }
    out
}

/// Which settlements have an area of a type of their own, of those that need one: the game takes the nearest (`BATTLE_LOCATIONS_MAP::
/// find_area`), so of the settlements an area is the nearest to, the others are fought over at the closest one's.
fn own_areas(settlements: &[Settlement], areas: &[Area], kind: &str, needs: impl Fn(&Settlement) -> bool) -> HashSet<usize> {
    let mut holder: HashMap<(i32, i32), (f64, usize)> = HashMap::new();
    for (i, s) in settlements.iter().enumerate().filter(|(_, s)| needs(s)) {
        let Some((x, y)) = s.place() else { continue };
        let away = |a: &Area| (f64::from(a.cell.0) - x).hypot(f64::from(a.cell.1) - y);
        let nearest = areas.iter().filter(|a| a.kind == kind).map(|a| (away(a), a.cell)).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((d, cell)) = nearest.filter(|n| n.0 <= FAR) {
            let first = holder.entry(cell).or_insert((d, i));
            if d < first.0 {
                *first = (d, i);
            }
        }
    }
    holder.into_values().map(|h| h.1).collect()
}

fn closest<'p>(settlements: &[Settlement], tiles: &[&'p MapPlacement]) -> Vec<Option<&'p MapPlacement>> {
    let mut pairs: Vec<(f64, usize, usize)> = settlements
        .iter()
        .enumerate()
        .flat_map(|(i, s)| tiles.iter().enumerate().map(move |(k, t)| (s.away(t.rect()), i, k)))
        .filter(|p| p.0 <= FAR)
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let (mut out, mut taken) = (vec![None; settlements.len()], vec![false; tiles.len()]);
    for (_, i, k) in pairs {
        if out[i].is_none() && !taken[k] {
            out[i] = Some(tiles[k]);
            taken[k] = true;
        }
    }

    out
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The battle goes wrong; else it is likely not as meant.
    pub error: bool,

    /// What it is about, without the counts and places in the text: the same on the map as it was, it was there before.
    pub key: String,
    pub text: String,
    pub cell: Option<(i32, i32)>,
}

/// A map to check.
pub struct Field<'a> {
    pub db: &'a TileDatabase,
    pub placed: &'a PlacedMap,
    pub areas: &'a [Area],

    /// The generator's rules (which tiles make which BCAs); none: what needs them is not checked.
    pub rules: Option<&'a Rules>,

    /// Its no-go map; none: what needs it is not checked.
    pub nogo: Option<&'a CellLayer>,
    pub files: &'a dyn Files,

    /// The projects' own `tile_upgrades.xml`; none: the packs'.
    pub upgrades: Option<&'a [u8]>,
}

/// A placement's tile as its folder in the packs (`terrain/tiles/battle/<set>/<tile>/<variation>`), and as it is told.
fn folder(p: &MapPlacement) -> String {
    wce_vfs::normalize(&format!("{}/{}", p.location, p.variation))
}

fn told(folder: &str) -> &str {
    folder.strip_prefix("terrain/tiles/battle/").unwrap_or(folder)
}

/// The cell a BCA made by a placement is centred on: half its unturned size from its corner (docs/re/terry.md).
fn centre(p: &MapPlacement) -> (i32, i32) {
    (p.x + p.w / 2, p.y + p.h / 2)
}

impl Field<'_> {
    /// All the checks.
    pub fn check(&self, battles: &Battles) -> Vec<Found> {
        let mut out = vec![];
        self.settlements(&battles.settlements, &mut out);
        self.gone(battles, &mut out);
        self.sizes(&mut out);
        self.areas(&mut out);
        self.unused(&mut out);
        self.presets(&battles.presets, &mut out);
        out
    }

    /// The settlements with no tile, or no BCA on it: their battles are fought at another's.
    fn settlements(&self, settlements: &[Settlement], out: &mut Vec<Found>) {
        let tiles = settlement_tiles(self.placed);
        let border = self.rules.map_or(32, |r| r.spec.map_border_for_outfield);
        let (w, h) = (self.placed.width as i32, self.placed.height as i32);
        let paired = paired(settlements, &tiles);
        let needs = |s: &Settlement| {
            let (port, walls) = (s.places.len() > 1, s.walls);
            let (walled, open) = (walls.is_some_and(|w| w != Walls::Never), walls.is_some_and(|w| w != Walls::Always));
            [walled, open, walled && port, open && port]
        };
        let own: Vec<HashSet<usize>> =
            SETTLEMENT_AREAS.iter().enumerate().map(|(k, kind)| own_areas(settlements, self.areas, kind, |s| needs(s)[k])).collect();
        for (i, (s, tile)) in settlements.iter().zip(&paired).enumerate() {
            let Some(&(x, y)) = s.places.last() else { continue };
            let here = (x.floor() as i32, y.floor() as i32);
            let Some(t) = tile else {
                // Two towns on one tile (TDD's Osgiliath, on both banks).
                let same = paired.iter().zip(settlements).find_map(|(p, of)| {
                    let r = (*p)?.rect().map(f64::from);
                    let on = s.places.iter().any(|&(x, y)| x >= r[0] - 4.0 && y >= r[1] - 4.0 && x < r[2] + 4.0 && y < r[3] + 4.0);
                    on.then_some((folder((*p)?), of.told()))
                });
                if let Some((tile, of)) = same {
                    out.push(Found {
                        error: false,
                        key: format!("no tile {}", s.region),
                        text: format!(
                            "{} at cell {}, {}: the only settlement tile there, {}, is {of}'s too, so both are fought over on it",
                            s.told(),
                            here.0,
                            here.1,
                            told(&tile)
                        ),
                        cell: Some(here),
                    });
                    continue;
                }

                out.push(Found {
                    error: true,
                    key: format!("no tile {}", s.region),
                    text: format!(
                        "{} at cell {}, {}: no settlement tile is painted there, so its battles are fought at the nearest other settlement",
                        s.told(),
                        here.0,
                        here.1
                    ),
                    cell: Some(here),
                });
                continue;
            };

            let (r, c) = (t.rect(), centre(t));
            if s.change == Change::Moved && s.off(r) > BESIDE {
                let away = s.off(r);
                out.push(Found {
                    error: false,
                    key: format!("away {}", s.region),
                    text: format!(
                        "{} was moved in the project to cell {}, {}, and its battles are still fought on its tile {} at {}, {}, {away:.0} \
                         cells away",
                        s.told(),
                        here.0,
                        here.1,
                        told(&folder(t)),
                        t.x,
                        t.y
                    ),
                    cell: Some(here),
                });
            }

            let inside = |a: &Area| (r[0]..=r[2]).contains(&a.cell.0) && (r[1]..=r[3]).contains(&a.cell.1);
            if s.walls == Some(Walls::Always)
                && self.areas.iter().any(|a| matches!(a.kind.as_str(), "settlement_unfortified" | "unfortified_port") && inside(a))
            {
                out.push(Found {
                    error: false,
                    key: format!("unwalled {}", s.region),
                    text: format!(
                        "{}: its tile {} at {}, {} has an area for battles without walls, and it always has walls",
                        s.told(),
                        told(&folder(t)),
                        t.x,
                        t.y
                    ),
                    cell: Some(c),
                });
            }

            let has = |k: usize| own[k].contains(&i) || self.areas.iter().any(|a| a.kind == SETTLEMENT_AREAS[k] && inside(a));
            let missing: Vec<&str> = (0..4).filter(|&k| needs(s)[k] && !has(k)).map(|k| SETTLEMENT_AREAS[k]).collect();
            if missing.is_empty() {
                continue;
            }

            let edge = c.0.min(c.1).min(w - c.0).min(h - c.1);
            let why = if edge < border {
                format!(
                    "its tile is {edge} cells from the map's edge and the generator makes none within {border}: move the tile, or make the \
                     area by hand"
                )
            } else {
                "generate the areas, or make one by hand".to_owned()
            };
            // A campaign looks for the first two only: the ports' are for custom battles.
            let error = missing.iter().any(|k| k.starts_with("settlement_"));
            let then =
                if error { "those battles are fought at the nearest other settlement with one" } else { "custom battles have none here" };
            out.push(Found {
                error,
                key: format!("no area {} {}", s.region, missing.join(" ")),
                text: format!(
                    "{}: its tile {} at {}, {} has no {} area by it, so {then}; {why}",
                    s.told(),
                    told(&folder(t)),
                    t.x,
                    t.y,
                    missing.join(" or ")
                ),
                cell: Some(c),
            });
        }
    }

    /// The deleted settlements whose areas are still there: battles nearby are fought in a town the campaign no longer has.
    fn gone(&self, battles: &Battles, out: &mut Vec<Found>) {
        for (s, t) in battles.gone.iter().zip(battles.tiles(self.placed).into_iter().skip(battles.settlements.len())) {
            let Some(t) = t else { continue };
            let r = t.rect();
            let on = |a: &&Area| (r[0]..=r[2]).contains(&a.cell.0) && (r[1]..=r[3]).contains(&a.cell.1);
            if !self.areas.iter().filter(on).any(|a| SETTLEMENT_AREAS.contains(&a.kind.as_str())) {
                continue;
            }

            out.push(Found {
                error: false,
                key: format!("gone {}", s.region),
                text: format!(
                    "{} is deleted in the project, and its tile {} at {}, {} still has its settlement battle areas",
                    s.told(),
                    told(&folder(t)),
                    t.x,
                    t.y
                ),
                cell: Some(centre(t)),
            });
        }
    }

    /// The painted sizes: what the building levels make of them (`tile_upgrades.xml`).
    fn sizes(&self, out: &mut Vec<Found>) {
        let tiles = settlement_tiles(self.placed);
        let read = self.upgrades.map(<[u8]>::to_vec).or_else(|| self.files.read(tile_upgrades::FILE).ok());
        let text = read.map(|b| String::from_utf8_lossy(&b).into_owned());
        let groups: Vec<UpgradeGroup> = text.map(|t| tile_upgrades::parse(&t)).unwrap_or_default();
        let mut used: BTreeMap<String, Vec<(i32, i32)>> = BTreeMap::new();
        for t in &tiles {
            used.entry(folder(t)).or_default().push(centre(t));
        }

        for (tile, at) in used.iter().filter(|_| !groups.is_empty()) {
            let ups: Vec<&String> = groups.iter().flat_map(|g| &g.upgrades).filter(|u| u.0 == *tile).map(|u| &u.1).collect();
            let place = format!("{} of them, the first at {}, {}", at.len(), at[0].0, at[0].1);
            if ups.is_empty() {
                out.push(Found {
                    error: false,
                    key: format!("no upgrade {tile}"),
                    text: format!(
                        "{} ({place}): no line of tile_upgrades.xml starts from it, so it stays as it is whatever the settlement's level or \
                         owner",
                        told(tile)
                    ),
                    cell: Some(at[0]),
                });
            }

            let mut gone: Vec<&str> = ups.iter().filter(|u| self.files.list(&format!("{u}/"), "").is_empty()).map(|u| told(u)).collect();
            gone.sort_unstable();
            gone.dedup();
            if !gone.is_empty() {
                out.push(Found {
                    error: true,
                    key: format!("upgrade gone {tile}"),
                    text: format!("{} ({place}): tile_upgrades.xml turns it into tiles no pack has: {}", told(tile), gone.join(", ")),
                    cell: Some(at[0]),
                });
            }
        }
    }

    /// A settlement's BCA inside a settlement's tile and off its centre, where the generator puts them: how far off.
    fn beside(&self, a: &Area) -> Option<String> {
        if !SETTLEMENT_AREAS.contains(&a.kind.as_str()) {
            return None;
        }

        let inside = |t: &&MapPlacement| {
            let r = t.rect();
            (r[0]..r[2]).contains(&a.cell.0) && (r[1]..r[3]).contains(&a.cell.1)
        };
        let tile = settlement_tiles(self.placed).into_iter().find(inside)?;
        let c = centre(tile);
        let off = [(a.cell.0 - c.0, "east", "west"), (a.cell.1 - c.1, "south", "north")]
            .into_iter()
            .filter(|o| o.0 != 0)
            .map(|(n, more, less)| format!("{} {}", n.abs(), if n > 0 { more } else { less }))
            .collect::<Vec<_>>()
            .join(" and ");
        Some(format!("off the centre of its tile {} (cells: {off}), where the generator puts it", told(&folder(tile))))
    }

    /// The BCAs against the tiles: on none that makes their type, twice on one, ambushes on a tile without the ambush's zones.
    fn areas(&self, out: &mut Vec<Found>) {
        let none = vec![];
        let types = self.rules.map_or(&none, |r| &r.spec.types);

        // Each tile and variation: the types it makes.
        let mut index: HashMap<(String, String), (usize, usize)> = HashMap::new();
        for (t, tile) in self.db.tiles.iter().enumerate() {
            for (v, var) in tile.variations.iter().enumerate() {
                index.entry((wce_vfs::normalize(&tile.location), var.location.to_ascii_lowercase())).or_insert((t, v));
            }
        }
        let mut makes: HashMap<(Arc<str>, Arc<str>), Vec<usize>> = HashMap::new();
        let mut centres: HashMap<(usize, (i32, i32)), &MapPlacement> = HashMap::new();
        for p in &self.placed.placements {
            let made = makes.entry((p.location.clone(), p.variation.clone())).or_insert_with(|| {
                let Some(&(t, v)) = index.get(&(wce_vfs::normalize(&p.location), p.variation.to_ascii_lowercase())) else { return vec![] };
                let one = placement(p, t, v);
                (0..types.len()).filter(|&k| in_list(self.db, &types[k].infield, &one)).collect()
            });
            for &k in made.iter() {
                centres.entry((k, centre(p))).or_insert(p);
            }
        }

        for set in self.rules.map(|r| unnamed(&r.spec, self.db, self.placed)).unwrap_or_default() {
            out.push(Found {
                error: false,
                key: format!("unnamed {set}"),
                text: format!("{set}: the battle area rules make no areas of its settlements (Export page, Rules... adds them)"),
                cell: None,
            });
        }

        // A mod's settlement tiles may be in no list of the kit's rules.
        let towns: HashSet<(i32, i32)> = settlement_tiles(self.placed).into_iter().map(centre).collect();
        let mut seen: HashSet<(&str, (i32, i32))> = HashSet::new();
        let mut ambushes: BTreeMap<String, Vec<(i32, i32)>> = BTreeMap::new();
        for a in self.areas {
            let (x, y) = a.cell;
            if !seen.insert((&a.kind, a.cell)) {
                out.push(Found {
                    error: false,
                    key: format!("twice {} {x} {y}", a.kind),
                    text: format!("{} ({}) at cell {x}, {y}: there is another of its type on the same place", a.name, a.kind),
                    cell: Some(a.cell),
                });
            }

            if types.is_empty() && SETTLEMENT_AREAS.contains(&a.kind.as_str()) && !towns.contains(&a.cell) {
                out.push(Found {
                    error: false,
                    key: format!("off its tile {} {x} {y}", a.kind),
                    text: format!("{} ({}) at cell {x}, {y}: {}", a.name, a.kind, self.beside(a).unwrap_or("on no settlement tile".into())),
                    cell: Some(a.cell),
                });
            }

            let Some(k) = types.iter().position(|t| t.name == a.kind && !t.infield.is_empty()) else { continue };
            match centres.get(&(k, a.cell)) {
                Some(p) if a.kind == "land_ambush" => ambushes.entry(folder(p)).or_default().push(a.cell),
                Some(_) => {}
                None if SETTLEMENT_AREAS.contains(&a.kind.as_str()) && towns.contains(&a.cell) => {}
                None => out.push(Found {
                    error: false,
                    key: format!("off its tile {} {x} {y}", a.kind),
                    text: format!(
                        "{} ({}) at cell {x}, {y}: {}",
                        a.name,
                        a.kind,
                        self.beside(a).unwrap_or("no tile there makes an area of its type".into())
                    ),
                    cell: Some(a.cell),
                }),
            }
        }

        for (tile, at) in ambushes {
            let file = self.files.read(&format!("{tile}/deployment_areas.xml"));
            if file.is_ok_and(|b| b.windows(10).any(|w| w == b"DAC_AMBUSH")) {
                continue;
            }

            out.push(Found {
                error: true,
                key: format!("ambush {tile}"),
                text: format!(
                    "{} ({} land_ambush areas on it, the first at {}, {}): the packs' tile has no ambush deployment areas \
                     (deployment_areas.xml), and an ambush there crashes the game",
                    told(&tile),
                    at.len(),
                    at[0].0,
                    at[0].1
                ),
                cell: Some(at[0]),
            });
        }
    }

    /// The ambush areas the game passes over: it takes the nearest whose cells all allow land battles. (Nearly half of the shipped map's.)
    /// Those with some of their cells allowed apart: painting the rest brings them back.
    fn unused(&self, out: &mut Vec<Found>) {
        let Some(l) = self.nogo else { return };
        let ambushes = self.areas.iter().filter(|a| a.kind == "land_ambush");
        let blocked: Vec<(usize, &Area)> = ambushes.map(|a| (blocked(l, Allowed::Land, a.cell), a)).filter(|b| b.0 > 0).collect();
        let (partly, wholly): (Vec<_>, Vec<_>) = blocked.into_iter().partition(|b| b.0 < CELLS);
        let mut say = |key: &str, text: String, at: &Area| {
            out.push(Found { error: false, key: key.to_owned(), text, cell: Some(at.cell) });
        };
        if let Some((_, a)) = wholly.first() {
            let text = format!(
                "{} land_ambush areas are never used, the first at {}, {}: the no-go map allows no land battles there. Generate \
                 leaves out those that are not protected",
                wholly.len(),
                a.cell.0,
                a.cell.1
            );
            say("no-go land_ambush", text, a);
        }

        if let Some((n, a)) = partly.iter().min_by_key(|b| b.0) {
            let text = format!(
                "{} land_ambush areas are never used for a part of their {CELLS} cells, where the no-go map allows no land battles ({n} of \
                 them at {}, {}): paint those for land battles, or leave them out. Generate lists them first",
                partly.len(),
                a.cell.0,
                a.cell.1
            );
            say("partly no-go land_ambush", text, a);
        }
    }

    /// The custom battles that stand on no area of their type.
    fn presets(&self, presets: &[Preset], out: &mut Vec<Found>) {
        for p in presets.iter().filter(|p| !NO_AREA.contains(&p.kind.as_str())) {
            // A BCA is 2048 units: 4 cells each way.
            let on = |a: &Area| a.kind == p.kind && (a.cell.0 - p.cell.0).abs() <= 4 && (a.cell.1 - p.cell.1).abs() <= 4;
            if self.areas.iter().any(on) {
                continue;
            }

            out.push(Found {
                error: true,
                key: format!("preset {}", p.key),
                text: format!(
                    "the custom battle {} at cell {}, {} stands on no {} area: move it (campaign_battle_presets), or make the area again",
                    p.key, p.cell.0, p.cell.1, p.kind
                ),
                cell: Some(p.cell),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use wce_terrain::bca::Spec;
    use wce_tile::battle_map::tile_db::{Tile, Variation};
    use wce_vfs::files::FolderFiles;

    use super::*;

    const TOWN: &str = "terrain\\tiles\\battle\\settlement_roman\\city_a";
    const WOOD: &str = "terrain\\tiles\\battle\\ambush\\wood_a";

    fn tile(location: &str, variation: &str) -> Tile {
        Tile {
            location: location.to_owned(),
            set: None,
            width: 8,
            height: 8,
            colour: [0.0; 3],
            mask: vec![],
            random_rotatable: false,
            encampable: false,
            variations: vec![Variation { location: variation.to_owned(), colour: [0.0; 3], barbarian: false }],
            links: vec![],
            link_targets: vec![],
            id: 0,
        }
    }

    fn placed(at: &[(&str, &str, i32, i32)]) -> PlacedMap {
        let placements = at
            .iter()
            .map(|&(l, v, x, y)| MapPlacement { location: l.into(), variation: v.into(), x, y, w: 8, h: 8, ..Default::default() })
            .collect();
        PlacedMap { width: 200, height: 200, placements, ..Default::default() }
    }

    fn area(kind: &str, cell: (i32, i32)) -> Area {
        Area { name: "BCA".to_owned(), kind: kind.to_owned(), cell }
    }

    fn town(region: &str, x: f64, y: f64) -> Settlement {
        Settlement { region: region.to_owned(), places: vec![(x, y)], walls: Some(Walls::Always), ..Default::default() }
    }

    fn preset(kind: &str, cell: (i32, i32)) -> Preset {
        Preset { key: format!("preset_{kind}"), kind: kind.to_owned(), cell }
    }

    /// The packs' tiles: the town's upgrades, an ambush tile without the ambush's zones.
    fn packs(name: &str) -> (std::path::PathBuf, FolderFiles) {
        let dir = std::env::temp_dir().join(format!("wce_battle_checks_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let battle = dir.join("terrain/tiles/battle");
        for t in ["settlement_roman/city_a/large", "ambush/wood_a/one"] {
            std::fs::create_dir_all(battle.join(t)).unwrap();
            std::fs::write(battle.join(t).join("deployment_areas.xml"), "<areas category='DAC_ATTACKER'/>").unwrap();
        }
        (dir.clone(), FolderFiles(dir))
    }

    fn keys(field: &Field, battles: &Battles) -> Vec<String> {
        field.check(battles).into_iter().map(|f| f.key).collect()
    }

    #[test]
    fn settlements_without_a_tile_or_an_area() {
        let (dir, files) = packs("settlements");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(TOWN, "large")] };
        let map = placed(&[(TOWN, "large", 100, 100), (TOWN, "large", 4, 60)]);
        let areas = [area("settlement_standard", (104, 104))];
        let field = Field { db: &db, placed: &map, areas: &areas, rules: None, nogo: None, files: &files, upgrades: None };
        // One on its tile; one by its side, which has no other; one whose tile is at the edge; one with nothing painted.
        let settlements = vec![town("a", 103.0, 103.0), town("b", 110.0, 103.0), town("c", 8.0, 64.0), town("d", 160.0, 20.0)];
        let found = field.check(&Battles { settlements, ..Default::default() });
        let of = |k: &str| found.iter().find(|f| f.key == k).unwrap_or_else(|| panic!("no {k} in {found:?}"));
        assert!(!of("no tile b").error && of("no tile b").text.contains("a's too"));
        assert!(
            of("no area c settlement_standard").error && of("no area c settlement_standard").text.contains("8 cells from the map's edge")
        );
        assert!(of("no tile d").error);
        assert_eq!(found.len(), 3, "{found:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_settlement_needs_the_areas_of_its_walls_and_port() {
        let (dir, files) = packs("needs");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(TOWN, "minor")] };
        let map = placed(&[(TOWN, "minor", 100, 100)]);
        let with = |walls, areas: &[Area]| {
            let s = Settlement { places: vec![(90.0, 103.0), (103.0, 103.0)], walls, ..town("a", 0.0, 0.0) };
            let field = Field { db: &db, placed: &map, areas, rules: None, nogo: None, files: &files, upgrades: None };
            keys(&field, &Battles { settlements: vec![s], ..Default::default() })
        };
        let at = |kinds: &[&str]| kinds.iter().map(|k| area(k, (104, 104))).collect::<Vec<_>>();
        let (walled, open) = (at(&["settlement_standard", "port_assault"]), at(&["settlement_unfortified", "unfortified_port"]));
        let both = [walled.clone(), open.clone()].concat();
        for (walls, areas) in [(Walls::Always, &walled), (Walls::Never, &open), (Walls::Sometimes, &both)] {
            assert!(with(Some(walls), areas).is_empty(), "{walls:?}");
        }
        assert_eq!(with(Some(Walls::Never), &walled), ["no area a settlement_unfortified unfortified_port"]);
        assert_eq!(with(Some(Walls::Sometimes), &both[..3]), ["no area a unfortified_port"]);
        assert_eq!(with(Some(Walls::Always), &both), ["unwalled a"]);
        assert!(with(None, &[]).is_empty());

        // One off its tile is its own, unless it is another settlement's, nearer to it.
        let two = |x| {
            let open = |s: Settlement| Settlement { walls: Some(Walls::Never), ..s };
            let map = placed(&[(TOWN, "minor", 40, 100), (TOWN, "minor", 60, 100)]);
            let areas = [area("settlement_unfortified", (x, 114))];
            let field = Field { db: &db, placed: &map, areas: &areas, rules: None, nogo: None, files: &files, upgrades: None };
            let settlements = vec![open(town("a", 44.0, 104.0)), open(town("b", 64.0, 104.0))];
            keys(&field, &Battles { settlements, ..Default::default() })
        };
        let missing = |keys: Vec<String>| keys.into_iter().filter(|k| k.starts_with("no area")).collect::<Vec<_>>();
        assert_eq!(missing(two(46)), ["no area b settlement_unfortified"]);
        assert_eq!(missing(two(62)), ["no area a settlement_unfortified"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sizes_no_building_level_changes() {
        let (dir, files) = packs("sizes");
        let write = |to: &str| {
            let xml = format!(
                "<UPGRADE_GROUP name='walls'><UPGRADE src='terrain/tiles/battle/settlement_roman/city_a/large/' dst='{to}'/></UPGRADE_GROUP>"
            );
            std::fs::write(dir.join(tile_upgrades::FILE), xml).unwrap();
        };
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(TOWN, "large"), tile(TOWN, "small")] };
        let large = placed(&[(TOWN, "large", 100, 100)]);
        let small = placed(&[(TOWN, "small", 100, 100)]);
        let field = |placed| Field { db: &db, placed, areas: &[], rules: None, nogo: None, files: &files, upgrades: None };
        write("terrain/tiles/battle/settlement_roman/city_a/large/");
        assert!(keys(&field(&large), &Battles::default()).is_empty());
        assert_eq!(keys(&field(&small), &Battles::default()), ["no upgrade terrain/tiles/battle/settlement_roman/city_a/small"]);
        write("terrain/tiles/battle/settlement_roman/city_b/large/");
        assert_eq!(keys(&field(&large), &Battles::default()), ["upgrade gone terrain/tiles/battle/settlement_roman/city_a/large"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn areas_against_the_tiles() {
        let (dir, files) = packs("areas");
        let spec = b"<root><global map_border_for_outfield='32'/><bca type='land_ambush'><infield>ambush/wood_a</infield></bca></root>";
        let rules = Rules { spec: Spec::parse(spec), roots: vec![] };
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(WOOD, "one")] };
        let map = placed(&[(WOOD, "one", 100, 100)]);
        let areas = [area("land_ambush", (104, 104)), area("land_ambush", (104, 104)), area("land_ambush", (150, 104))];
        let field = Field { db: &db, placed: &map, areas: &areas, rules: Some(&rules), nogo: None, files: &files, upgrades: None };
        let ambush = "ambush terrain/tiles/battle/ambush/wood_a/one";
        assert_eq!(keys(&field, &Battles::default()), ["twice land_ambush 104 104", "off its tile land_ambush 150 104", ambush]);
        std::fs::write(dir.join("terrain/tiles/battle/ambush/wood_a/one/deployment_areas.xml"), "<a category='DAC_AMBUSH'/>").unwrap();
        assert!(!keys(&field, &Battles::default()).contains(&ambush.to_owned()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ambush_areas_on_no_go_cells() {
        let (dir, files) = packs("nogo");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![] };
        let map = placed(&[]);
        let areas = [(20, "land_ambush"), (40, "land_ambush"), (60, "river_crossing"), (80, "land_ambush")].map(|(x, k)| area(k, (x, 20)));
        let mut nogo = CellLayer::filled(200, 200, true, Allowed::Land.colour());
        nogo.paint(43, 23, Allowed::Nothing.colour());
        nogo.paint(60, 20, Allowed::Nothing.colour());
        (12..28).flat_map(|y| (72..88).map(move |x| (x, y))).for_each(|(x, y)| assert!(nogo.paint(x, y, Allowed::Nothing.colour())));
        let found = Field { db: &db, placed: &map, areas: &areas, rules: None, nogo: Some(&nogo), files: &files, upgrades: None }
            .check(&Battles::default());
        let of: Vec<_> = found.iter().filter(|f| f.key.ends_with("no-go land_ambush")).map(|f| (f.key.as_str(), f.cell)).collect();
        assert_eq!(of, [("no-go land_ambush", Some((80, 20))), ("partly no-go land_ambush", Some((40, 20)))]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_settlements_area_off_its_tiles_centre() {
        let (dir, files) = packs("beside");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(TOWN, "large")] };
        let map = placed(&[(TOWN, "large", 100, 100)]);
        let areas = [area("settlement_standard", (104, 106)), area("settlement_standard", (90, 104))];
        let found = Field { db: &db, placed: &map, areas: &areas, rules: None, nogo: None, files: &files, upgrades: None }
            .check(&Battles::default());
        assert!(found[0].text.contains("settlement_roman/city_a/large (cells: 2 south)"), "{found:?}");
        assert!(found[1].text.ends_with("on no settlement tile"), "{found:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn custom_battles_on_no_area() {
        let (dir, files) = packs("presets");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![] };
        let map = placed(&[]);
        let areas = [area("land_ambush", (50, 50))];
        let field = Field { db: &db, placed: &map, areas: &areas, rules: None, nogo: None, files: &files, upgrades: None };
        let with = |p| Battles { presets: vec![p], ..Default::default() };
        assert!(keys(&field, &with(preset("land_ambush", (54, 47)))).is_empty());
        assert!(keys(&field, &with(preset("land_normal", (120, 120)))).is_empty());
        assert_eq!(keys(&field, &with(preset("land_ambush", (55, 50)))), ["preset preset_land_ambush"]);
        assert_eq!(keys(&field, &with(preset("land_bridge", (50, 50)))), ["preset preset_land_bridge"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_a_project_did_to_the_settlements() {
        let game =
            Battles { settlements: vec![town("a", 10.0, 10.0), town("b", 50.0, 50.0), town("c", 104.0, 104.0)], ..Default::default() };
        let own = Battles { settlements: vec![town("a", 10.2, 10.0), town("b", 60.0, 50.0), town("d", 90.0, 90.0)], ..Default::default() };
        let own = own.changed_from(&game);
        let changes: Vec<Change> = own.settlements.iter().map(|s| s.change).collect();
        assert_eq!(changes, [Change::None, Change::Moved, Change::Made]);
        assert_eq!(own.gone.iter().map(|s| (s.region.as_str(), s.change)).collect::<Vec<_>>(), [("c", Change::Gone)]);

        // The deleted one's tile is no other's, and still has its area.
        let (dir, files) = packs("gone");
        let db = TileDatabase { sets: vec![], climates: vec![], tiles: vec![tile(TOWN, "large")] };
        let map = placed(&[(TOWN, "large", 100, 100)]);
        let left = Battles { settlements: vec![], ..own };
        let areas = [area("settlement_standard", (104, 104))];
        let field = |areas| Field { db: &db, placed: &map, areas, rules: None, nogo: None, files: &files, upgrades: None };
        assert_eq!(keys(&field(&areas), &left), ["gone c"]);
        assert!(keys(&field(&[]), &left).is_empty());

        // One moved by its tile is on it still; one moved further is told.
        let moved = |x| Battles { settlements: vec![Settlement { change: Change::Moved, ..town("a", x, 104.0) }], ..Default::default() };
        assert!(keys(&field(&areas), &moved(111.0)).is_empty());
        assert_eq!(keys(&field(&areas), &moved(115.0)), ["away a"]);

        // One moved out of reach has the tile it left, once it has no other.
        let far = Settlement { was: Some((104.0, 104.0)), change: Change::Moved, ..town("a", 180.0, 104.0) };
        let far = Battles { settlements: vec![far], ..Default::default() };
        assert_eq!(keys(&field(&areas), &far), ["away a"]);
        let both = placed(&[(TOWN, "large", 100, 100), (TOWN, "large", 176, 100)]);
        assert_eq!(far.tiles(&both)[0].map(|t| t.x), Some(176));

        // A port's battle is at the port, however near the town is.
        let mut port = moved(104.0);
        port.settlements[0].places.push((130.0, 104.0));
        assert_eq!(keys(&field(&areas), &port), ["away a", "no area a port_assault"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
