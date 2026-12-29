//! Launch in game (docs/plans/launch_in_game.md; the command line: docs/re/game_command_line.md): the open tile, exported, in a battle the
//! game starts straight into, with the tile's exported files, the tile database and the battle's XML. Two ways to hand them over:
//!
//! - **loose**: a working directory (`add_working_directory`), with only the mod packs the tile's assets need ([`needs`]).
//!   A mod pack's file wins over a loose one, so when a needed pack has a path the tile ships (TDD's tile database), that launch uses the
//!   pack instead;
//! - **pack** (the default of the Tile tool's launch settings): a mod pack `data\wce_launch.pack` (the game takes mod packs from `data\`
//!   and the working directories) named first (first listed wins), then the mod packs chosen in the editor. It is removed when the game
//!   exits, or at the next launch or start of the editor; it carries a marker, so a pack of that name the editor did not write is never
//!   removed.
//!
//! The launcher's `used_mods.txt` is never touched.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Child;

use wce_vfs::uses::{asset_paths, followed};
use wce_vfs::{LaunchFacts, ModPack, Vfs, normalize};

use crate::TileWeather;
use crate::config::{Army, LaunchConfig, Player};

/// The launch pack, in the game's data folder.
pub const LAUNCH_PACK: &str = "wce_launch.pack";

/// The battle's XML in the launch pack (a path of the editor's own, so no pack shadows it).
pub const BATTLE_XML: &str = "script/wce/wce_launch.xml";

/// The file that marks a launch pack as the editor's.
const MARKER: &str = "script/wce/wce_launch_pack.txt";
const MARKER_TEXT: &[u8] = b"Written by Warscape Community Editor's Launch in game; removed when the game exits.\n";

/// Game units of a tile cell (128 m).
pub const CELL_UNITS: f64 = 256.0;

/// The battle's map.
#[derive(Clone, Debug, PartialEq)]
pub enum BattleMap {
    /// The tile alone: its variation folder (`terrain/tiles/battle/<set>/<tile>/<variation>`), or a custom battle map's folder made of it
    /// (`terrain/battles/<map>/`, a siege: gate G3x).
    Tile(String),

    /// A position in a battle map: the map's folder (`terrain/battles/<map>/`) and the tile's centre in fractions of its tile map (y from
    /// the top: the Londinium benchmark's 0.152559, 0.22547 is the centre of its settlement location in main_attila_map, cell 310, 324).
    Position { map: String, x: f64, y: f64 },
}

/// The battle's weather, as the battle XML words it.
#[derive(Clone, Debug, PartialEq)]
pub struct BattleWeather {
    /// An `.environment` of the packs. Attila crashes while loading a battle without one (docs/re/battle_xml.md).
    pub environment: String,

    /// `Spring` .. `Winter`.
    pub season: &'static str,

    /// `dry`, `rain`, `snow`.
    pub precipitation: &'static str,

    /// `day`, `night`.
    pub time_of_day: &'static str,

    /// The climate of the weather list's filter (`ROME_Atlantic`); empty: any. Not written into the battle (the game reads no
    /// `<Climate>`): it picks the ground textures the loose files carry.
    pub climate: String,
}

impl BattleWeather {
    /// The weather a tile is lit with: its file, and its list's filters (environment_map.xml values; a filter that is "any" takes autumn,
    /// dry, day).
    pub fn from_tile(w: &TileWeather) -> Self {
        let q = |k: &str| w.query.get(k).map(String::as_str).filter(|v| !v.is_empty() && !v.contains(',')).unwrap_or("");
        let season = match q("season") {
            "sp" => "Spring",
            "su" => "Summer",
            "wi" => "Winter",
            _ => "Autumn",
        };

        let precipitation = match q("precipitation") {
            "rain" | "storm" => "rain",
            "snow" => "snow",
            _ => "dry",
        };

        let time_of_day = if q("time_of_day") == "night" { "night" } else { "day" };
        Self { environment: w.file.clone(), season, precipitation, time_of_day, climate: q("climate").to_owned() }
    }
}

/// The note of a coast tile launched alone (checked in game, 2026-10-30, with the game's own tile too): the game places it without its
/// sea level, so the tile is dry ground down to its edges, the sea only around it, and the plants of its sea bed stand in the air.
pub const COAST_ALONE_NOTE: &str = " (a coast tile alone: the game draws it without its sea level, dry ground to the tile's edges and its sea-bed \
     plants in the air; launch it at a placement: Settings > Tile, The Map context's placement)";

/// Rome 2 with the tile alone (user report 2026-11-01: only water across the map): its battles all name a battle map's folder
/// (`terrain/battles/<map>/`, `BattleTerrain/presets/<preset>/`), and its battle map loader (fn 0x114e8a40) reads the folder's
/// `tile_map.index` / `tile_map.tiles` (fns 0x115ba230, 0x115baa10); no path for a lone tile was found (static analysis only).
pub const ROME_2_ALONE_NOTE: &str = " (Rome 2 loads a battle on a battle map: the tile alone came up as open sea in game; launch it at a placement: Settings > Tile, The Map context's placement)";

/// The climate a tile launched alone has in game: the battle map's cell climate, and a lone tile has no cells (index 0 of the tile
/// database's climates; checked in game, 2026-10-30). The game reads no `<Climate>` in the battle XML.
pub const ALONE_CLIMATE: &str = "default";

pub use wce_tile::tile_sets::coastal_set;

/// What the battle XML is made from.
pub struct Battle<'a> {
    pub map: BattleMap,

    /// The tile's size in cells.
    pub cells: (u32, u32),
    pub weather: BattleWeather,

    /// The sea's surface (a key of `sea_surfaces_tables`, e.g. `wind_level_2`); empty: none written. A battle whose map has sea needs it:
    /// without it the game crashes while loading a coast tile (alone or at a placement on the campaign map; access violation).
    pub sea_surface: String,

    /// The battle's setup: its type (chosen: [`LaunchConfig::refusal`] is the caller's), walls, defences, weather overrides and armies.
    pub config: &'a LaunchConfig,

    /// What the game's battle XML has.
    pub facts: &'a LaunchFacts,

    /// The tile's deployment zones (a tile alone; at a map position the map's own are the game's): each army's area is the one of its
    /// `deployment_area_alliance_index`, its units inside it. None: the whole tile for both, as the benchmarks have it.
    pub zones: &'a [Zone],
}

/// A tile's deployment zone in the battle's frame (a tile alone: scene units from the tile's centre, +y its +z; docs/re/game_command_
/// line.md, "The battle's frame"): its `alliance_id`, its polygons with their boundary types.
#[derive(Clone, Debug, Default)]
pub struct Zone {
    pub alliance: u32,
    pub polygons: Vec<(&'static str, Vec<[f64; 2]>)>,
}

impl Zone {
    /// The battle XML's boundary type of a polygon kind.
    pub fn boundary_type(kind: wce_siege::ZoneKind) -> &'static str {
        match kind {
            wce_siege::ZoneKind::Additive => "standard additive",
            wce_siege::ZoneKind::Subtractive => "standard subtractive",
            wce_siege::ZoneKind::GuerrillaAdditive => "guerrilla exclusion additive",
            wce_siege::ZoneKind::GuerrillaSubtractive => "guerrilla exclusion subtractive",
        }
    }

    /// The point of the zone (in a standard additive polygon and no standard subtractive one, `margin` from their edges) nearest `near`,
    /// on a 10 unit grid within `half` of the centre, at least `gap` from every point of `taken`.
    pub fn spot(&self, near: [f64; 2], half: (f64, f64), margin: f64, taken: &[[f64; 2]], gap: f64) -> Option<[f64; 2]> {
        use wce_siege::raster::{dist, inside};
        let of = |t: &'static str| self.polygons.iter().filter(move |(k, p)| *k == t && p.len() >= 3).map(|(_, p)| p);
        let edge_gap = |p: [f64; 2]| {
            of("standard additive")
                .chain(of("standard subtractive"))
                .flat_map(|poly| (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()])))
                .map(|(a, b)| {
                    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
                    dist(p, [a[0] + t * dx, a[1] + t * dz])
                })
                .fold(f64::MAX, f64::min)
        };
        let ok = |p: [f64; 2]| {
            of("standard additive").any(|poly| inside(p, poly))
                && !of("standard subtractive").any(|poly| inside(p, poly))
                && edge_gap(p) >= margin
        };
        let (nx, nz) = ((half.0 / 10.0) as i64, (half.1 / 10.0) as i64);
        (-nx..=nx)
            .flat_map(|i| (-nz..=nz).map(move |j| [i as f64 * 10.0, j as f64 * 10.0]))
            .filter(|&p| taken.iter().all(|&t| dist(p, t) >= gap) && ok(p))
            .min_by(|a, b| dist(*a, near).total_cmp(&dist(*b, near)))
    }
}

/// What an alliance is in the battle: the attackers, the defenders, or a further side (its alliance index, its zone's `alliance_id`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Attackers,
    Defenders,
    Other(u32),
}

/// Text for an XML attribute or element.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Unit spacing in an army's block (game units), units a row, and the gap between a side's armies.
const UNIT_GAP: f64 = 40.0;
const ROW: usize = 8;
const ARMY_GAP: f64 = 360.0;

/// The battle's XML (the benchmarks' format, as `benchmarks/londinium.benchmark` points at; docs/re/game_command_line.md; each element as
/// the in-game gates of docs/re/battle_xml.md have it): both sides' armies, each in rows across the tile's centre (in its deployment zone
/// when the tile has one), the attacker's assault equipment in front of it, the defender's wall artillery (the game mounts it on the walls;
/// gate G6), a siege's defences and walls, an hour long by default, no script. The sizes are those of the tested 8 x 8 tile (2048 units:
/// playable area 1800, deployment 950 from the centre, units 400 from it) scaled to the tile. The elements a game's engine lacks are left
/// out (Rome 2's: the alliances' indices, the settlement upgrades, a siege's extras).
pub fn battle_xml(b: &Battle) -> String {
    let c = b.config;
    let half = (f64::from(b.cells.0.max(1)) * CELL_UNITS / 2.0, f64::from(b.cells.1.max(1)) * CELL_UNITS / 2.0);
    let (dx, dy) = ((half.0 * 0.93).round(), (half.1 * 0.93).round());
    let reach = (half.0.min(half.1) * 0.4).round();
    let playable = (half.0.min(half.1) * 2.0 * 0.88).round();
    let settlement = c.battle.is_some_and(|t| t.settlement());
    let extras = c.battle.is_some_and(|t| t.walled()) && b.facts.siege_extras;

    let boundary = |kind: &str| {
        format!(
            "\t\t\t\t<boundary type='{kind}'>\n\t\t\t\t\t<position x='{x0}' y='{y0}'/>\n\t\t\t\t\t<position x='{x0}' y='{dy}'/>\n\t\t\t\t\t<position x='{dx}' y='{dy}'/>\n\
             \t\t\t\t\t<position x='{dx}' y='{y0}'/>\n\t\t\t\t\t<orientation radians=\"0.00\"/>\n\t\t\t\t</boundary>\n",
            x0 = -dx,
            y0 = -dy
        )
    };

    let unit_xml = |tag: &str, name: Option<&str>, key: &str, at: [f64; 2], experience: u8| {
        let open = match name {
            Some(n) => format!("<{tag} script_name=\"{n}\">"),
            None => format!("<{tag}>"),
        };
        format!(
            "\t\t\t{open}\n\t\t\t\t<unit_type type=\"{}\"/>\n\t\t\t\t<position x=\"{:.0}\" y=\"{:.0}\"/>\n\t\t\t\t<orientation radians=\"0\"/>\n\
             \t\t\t\t<width metres=\"20\"/>\n\t\t\t\t<unit_experience level=\"{experience}\"/>\n\t\t\t</{tag}>\n",
            esc(key),
            at[0],
            at[1]
        )
    };

    let army = |index: usize, count: usize, army: &Army, role: Role, taken: &std::cell::RefCell<Vec<[f64; 2]>>| {
        let attacker = role == Role::Attackers;
        let mut a = format!("\t\t<army>\n\t\t\t<faction>{}</faction>\n", esc(&army.faction));
        // The deployment zone by role, whichever alliance the player is in: the tile's zone 0 the attacker's, 1 the defender's (G0); a
        // further side's, its alliance's (G7b).
        let zone_index: u32 = match role {
            Role::Attackers => 0,
            Role::Defenders => 1,
            Role::Other(k) => k,
        };
        if b.facts.alliance_indices {
            a += &format!("\t\t\t<deployment_area_alliance_index>{zone_index}</deployment_area_alliance_index>\n");
        }

        // The tile's zone of the army's index, when it has one: its polygons as they are, the units in it (where they would stand without).
        let zone = b.zones.iter().find(|z| z.alliance == zone_index).filter(|z| z.polygons.iter().any(|(k, _)| *k == "standard additive"));
        // Each piece at the zone's free point nearest its slot, a unit's spacing from the alliance's others (the slot itself when the zone
        // has no room left, or the tile no zone).
        let place = |near: [f64; 2]| {
            let mut taken = taken.borrow_mut();
            let at = zone.and_then(|z| z.spot(near, (dx, dy), 25.0, &taken, UNIT_GAP)).unwrap_or(near);
            taken.push(at);
            at
        };
        a += "\t\t\t<deployment_area>\n";
        match zone {
            Some(z) => {
                for (kind, pts) in &z.polygons {
                    a += &format!("\t\t\t\t<boundary type='{kind}'>\n");
                    for p in pts {
                        a += &format!("\t\t\t\t\t<position x='{:.0}' y='{:.0}'/>\n", p[0], p[1]);
                    }

                    a += "\t\t\t\t\t<orientation radians=\"0.00\"/>\n\t\t\t\t</boundary>\n";
                }
            }
            None => {
                a += &boundary("standard additive");
                a += &boundary("guerrilla exclusion additive");
                if attacker {
                    a += &boundary("guerrilla exclusion subtractive");
                }
            }
        }

        a += "\t\t\t</deployment_area>\n";

        // The army's block: its armies side by side across the centre line, rows going back from the centre (a further side's at the
        // centre, moved into its zone).
        let (y, back) = match role {
            Role::Attackers => (reach, 1.0),
            Role::Defenders => (-reach, -1.0),
            Role::Other(_) => (0.0, 1.0),
        };
        let ax = (index as f64 - (count as f64 - 1.0) / 2.0) * ARMY_GAP;
        let across = |i: usize, n: usize| ax + ((i % ROW) as f64 - (n.min(ROW) as f64 - 1.0) / 2.0) * UNIT_GAP;

        // Assault equipment, one item per piece, in front of the army (gate G5e).
        let items: Vec<&str> = army.assault_equipment.iter().flat_map(|q| std::iter::repeat_n(q.key.as_str(), q.count as usize)).collect();
        if extras && attacker && !items.is_empty() {
            a += "\t\t\t<assault_equipment>\n";
            for (i, key) in items.iter().enumerate() {
                let at = place([across(i, items.len()), y - back * (UNIT_GAP * 1.5 + (i / ROW) as f64 * UNIT_GAP)]);
                a += &format!(
                    "\t\t\t\t<assault_equipment_item equipment_name=\"{}\">\n\t\t\t\t<position x=\"{:.0}\" y=\"{:.0}\"/>\n\
                     \t\t\t\t<orientation radians=\"0\"/>\n\t\t\t\t</assault_equipment_item>\n",
                    esc(key),
                    at[0],
                    at[1]
                );
            }

            a += "\t\t\t</assault_equipment>\n";
        }

        let side = match role {
            Role::Attackers => "a".to_owned(),
            Role::Defenders => "d".to_owned(),
            Role::Other(k) => format!("s{}_", k + 1),
        };
        for (i, u) in army.units.iter().enumerate() {
            let at = place([across(i, army.units.len()), y + back * (i / ROW) as f64 * UNIT_GAP]);
            a += &unit_xml("unit", Some(&format!("wce_{side}{}_{}", index + 1, i + 1)), &u.key, at, u.experience);
        }

        // Wall artillery: the game mounts each piece on the walls, wherever it is placed (gate G6 placed them all at one point).
        if extras && role == Role::Defenders {
            for u in &army.wall_artillery {
                let at = zone.and_then(|z| z.spot([ax, y], (dx, dy), 25.0, &[], 0.0)).unwrap_or([ax, y]);
                a += &unit_xml("building_mountable_artillery", None, &u.key, at, u.experience);
            }
        }

        a + "\t\t</army>\n"
    };

    let alliance = |id: u32, armies: &[Army], role: Role| {
        let attacker = role == Role::Attackers;
        let mut a = format!("\t<alliance id=\"{id}\">\n");
        let taken = std::cell::RefCell::new(vec![]);
        for (i, x) in armies.iter().enumerate() {
            a += &army(i, armies.len(), x, role, &taken);
        }

        a += "\t\t<victory_condition>\n\t\t\t<kill_or_rout_enemy></kill_or_rout_enemy>\n\t\t</victory_condition>\n";
        if attacker && settlement {
            a += "\t\t<victory_condition>\n\t\t\t<capture_settlement></capture_settlement>\n\t\t</victory_condition>\n";
        }

        if role == Role::Defenders {
            a += "\t\t<starting_tickets>100</starting_tickets>\n";
        }

        a += "\t\t<rout_position x=\"0.00\" y=\"0.00\"/>\n";
        if attacker {
            a += "\t\t<deploys_first></deploys_first>\n";
        }

        a + "\t</alliance>\n"
    };

    let w = &b.weather;
    let or = |mine: &str, given: &str| if mine.trim().is_empty() { given.to_owned() } else { mine.trim().to_owned() };
    let environment = or(&c.weather.environment, &w.environment);
    let sea_surface = or(&c.weather.sea_surface, &b.sea_surface);
    let mut x = String::from("<?xml version=\"1.0\"?>\n<!-- Warscape Community Editor: Launch in game -->\n<battle>\n");
    // The player's side is alliance 0 (gate G11: the attackers there too); the defenders own the battlefield and win at the time limit.
    let defenders = u32::from(c.player == Player::Attackers);
    if defenders == 0 {
        x += &alliance(0, &c.defenders, Role::Defenders);
        x += &alliance(1, &c.attackers, Role::Attackers);
    } else {
        x += &alliance(0, &c.attackers, Role::Attackers);
        x += &alliance(1, &c.defenders, Role::Defenders);
    }

    // Further sides (the non-vanilla features): alliance 2 and on, each in its own zone, plain (gate G7b).
    for (i, o) in c.others.iter().enumerate() {
        let k = i as u32 + 2;
        x += &alliance(k, &o.armies, Role::Other(k));
    }

    x += &format!(
        "\t<battle_description>\n\t\t<time_of_day>{}</time_of_day>\n\t\t<season>{}</season>\n\t\t<precipitation_type>{}</precipitation_type>\n\
         \t\t<type>{}</type>\n\t\t<duration>{}</duration>\n\t\t<timeout_winning_alliance_index>{defenders}</timeout_winning_alliance_index>\n",
        esc(&or(&c.weather.time_of_day, w.time_of_day)),
        esc(&or(&c.weather.season, w.season)),
        esc(&or(&c.weather.precipitation, w.precipitation)),
        c.battle.map_or("land_normal", |t| t.xml_type()),
        c.duration
    );
    if b.facts.alliance_indices {
        x += &format!("\t\t<battlefield_owner_alliance_index>{defenders}</battlefield_owner_alliance_index>\n");
    }

    let subculture = or(&c.subculture, b.facts.subculture);
    if !subculture.is_empty() {
        x += &format!("\t\t<subculture>{}</subculture>\n", esc(&subculture));
    }

    x += "\t</battle_description>\n";

    // A siege's defences: health 0 to 1 (gate G5e: the benchmark's 0.05 and 0.25 are walls full of holes).
    if extras {
        let d = &c.defences;
        x += &format!(
            "\t<fortification_wall_damage>{:.2}</fortification_wall_damage>\n\t<fortification_building_damage>{:.2}</fortification_building_damage>\n\
             \t<fortification_wall_breaches>{}</fortification_wall_breaches>\n",
            d.wall_health.clamp(0.0, 1.0),
            d.building_health.clamp(0.0, 1.0),
            d.breaches
        );
        if d.boiling_oil {
            x += "\t<boiling_oil></boiling_oil>\n";
        }
    }

    if !sea_surface.is_empty() {
        x += &format!("\t<sea_surface_name>{}</sea_surface_name>\n", esc(&sea_surface));
    }

    if !environment.is_empty() {
        x += &format!(
            "\t<weather>\n\t\t<prevailing_wind x=\"0.00\" y=\"9.00\"/>\n\t\t<environment_key>{}</environment_key>\n\t</weather>\n",
            esc(&environment)
        );
    }

    // No <Climate> nor <Season> element: the game reads neither (no such tag in its battle XML reader; the ground's climate is the map's,
    // the season battle_description's).
    if c.skip_deployment {
        x += "\t<skip_deployment></skip_deployment>\n";
    }

    x += "\t<battle_map_definition>\n";
    match &b.map {
        BattleMap::Tile(folder) => x += &format!("\t\t<name>{}</name>\n", esc(folder)),
        BattleMap::Position { map, x: px, y: py } => {
            x += &format!("\t\t<name>{}</name>\n\t\t<tile_map_position x=\"{px:.6}\" y=\"{py:.6}\">/</tile_map_position>\n", esc(map));
        }
    }

    // The walls: a settlement's variation at a placement (gate G4b), the escalation that has its gates and towers (gate G3x).
    if settlement && b.facts.tile_upgrades {
        for u in c.tile_upgrades.iter().filter(|u| !u.trim().is_empty()) {
            x += &format!("\t\t<tile_upgrade>{}</tile_upgrade>\n", esc(u.trim()));
        }
    }

    x + &format!("\t</battle_map_definition>\n\t<playable_area dimension=\"{playable}\"></playable_area>\n</battle>\n")
}

/// How the tile reaches the game.
#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    /// A working directory of loose files (its path).
    Loose(PathBuf),

    /// The launch pack in `data\`.
    Pack,
}

/// The game's command line: the working directories of the mods outside `data\` (the Workshop's), as the launcher gives them, the launch
/// pack first of the packs (first listed wins), `mods`, the working directory of the loose files, no intro movies, and the battle.
pub fn command_line(delivery: &Delivery, mods: &[ModPack]) -> String {
    // As the launcher writes its own: forward slashes. A Linux path is the game's under Proton: `Z:` is `/`.
    let folder = |dir: &Path| {
        let dir = dir.to_string_lossy().replace('\\', "/");
        let drive = if dir.starts_with('/') { "Z:" } else { "" };
        format!("{drive}{}", dir.trim_end_matches('/'))
    };
    let mods = mods.iter().filter(|m| !m.name.eq_ignore_ascii_case(LAUNCH_PACK)).collect::<Vec<_>>();
    let mut c = Vec::new();
    for dir in mods.iter().filter_map(|m| m.source.working_dir()) {
        let dir = format!("add_working_directory \"{}\";", folder(dir));
        if !c.contains(&dir) {
            c.push(dir);
        }
    }

    if *delivery == Delivery::Pack {
        c.push(format!("mod \"{LAUNCH_PACK}\";"));
    }

    for m in mods {
        c.push(format!("mod \"{}\";", m.name));
    }

    if let Delivery::Loose(dir) = delivery {
        c.push(format!("add_working_directory \"{}/\";", folder(dir)));
    }

    c.push(format!("show_frontend_movies false; game_startup_mode battle {BATTLE_XML};"));
    c.join(" ")
}

/// What a launch's loose files need from the mod packs ([`needs`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Needs {
    /// The mod packs that serve a dependency, highest priority first, with one dependency each serves (why it loads).
    pub mods: Vec<(String, String)>,

    /// A pack that loads (the release's, a needed mod) and also has a path the launch ships, as (pack, path): its file wins over the loose
    /// one.
    pub shadowing: Vec<(String, String)>,

    /// Dependencies read from the editor's loose folders (its own edits in the project's loose folder, the user's loose folders): the launch
    /// carries them.
    pub overlay: Vec<String>,

    /// The files followed (asset paths in the shipped files, in the models they name, and so on).
    pub followed: usize,
}

/// The mod packs a launch's loose files need, read from the editor's mounted files (`vfs`: the release, the mod packs chosen in the
/// editor and its loose folders): the files of the buildings (`rigidmodels/buildings/<key>/`), every asset path in the shipped files and,
/// in turn, in the models, technical files and definitions those name (`prefixes`: whole folders more, like the climate's ground
/// textures), the pack each is read from; and the mod packs whose database tables (`tables`, like `models_building_tables`) hold one of
/// `keys` (the buildings', the armies'). `shipped`: the paths the launch ships, for [`Needs::shadowing`].
pub fn needs(
    vfs: &Vfs,
    shipped: &[(String, Vec<u8>)],
    buildings: &[String],
    prefixes: &[String],
    tables: &[&str],
    keys: &[String],
) -> Needs {
    let packs = vfs.packs();
    let mut why: BTreeMap<usize, String> = BTreeMap::new();
    let mut out = Needs::default();
    let shipped_paths: HashSet<String> = shipped.iter().map(|(p, _)| normalize(p)).collect();

    // The dependencies, followed breadth first.
    let mut queue: Vec<String> = vec![];
    for key in buildings {
        let _a = wce_foundation::activity::start(format!("Dependencies: the files of building {key}"));
        queue.extend(vfs.list(&format!("rigidmodels/buildings/{key}/"), "").into_iter().map(str::to_owned));
    }

    for prefix in prefixes {
        queue.extend(vfs.list(prefix, "").into_iter().map(str::to_owned));
    }

    {
        let _a = wce_foundation::activity::start(format!("Dependencies: asset paths in the {} shipped files", shipped.len()));
        for (path, bytes) in shipped {
            queue.extend(asset_paths(path, bytes));
        }
    }

    let mut seen = HashSet::new();
    let following = wce_foundation::activity::start("Dependencies: following models and definitions to their textures");
    while let Some(path) = queue.pop() {
        if shipped_paths.contains(&path) || !seen.insert(path.clone()) {
            continue;
        }

        let Some(owner) = vfs.owner(&path) else { continue };
        let pack = &packs[owner];
        if pack.loose {
            out.overlay.push(path.clone());
        } else if pack.is_mod {
            why.entry(owner).or_insert_with(|| path.clone());
        }

        if followed(&path)
            && let Ok(bytes) = vfs.read(&path)
        {
            out.followed += 1;
            queue.extend(asset_paths(&path, &bytes));
        }
    }

    drop(following);

    // The database rows: a mod pack's table files that hold a key the release's tables lack (a mod's own building or unit; a key of the
    // release is found in a mod's copy of a whole table too, which it does not need), as its strings are stored: UTF-8 or UTF-16 LE.
    let in_tables = |i: usize, needle: &(String, Vec<u8>, Vec<u8>)| {
        tables
            .iter()
            .flat_map(|t| vfs.list(&format!("db/{t}/"), ""))
            .filter(|p| vfs.owners(p).contains(&i))
            .any(|p| vfs.read_from(i, p).is_ok_and(|b| contains(&b, &needle.1) || contains(&b, &needle.2)))
    };

    let release: Vec<usize> = packs.iter().enumerate().filter(|(_, p)| !p.is_mod && !p.loose).map(|(i, _)| i).collect();
    let needles: Vec<(String, Vec<u8>, Vec<u8>)> = {
        let _a = wce_foundation::activity::start("Dependencies: the armies' and buildings' keys in the game's tables");
        keys.iter()
            .filter(|k| !k.is_empty())
            .map(|k| (k.clone(), k.as_bytes().to_vec(), k.encode_utf16().flat_map(u16::to_le_bytes).collect()))
            .filter(|n| !release.iter().any(|&i| in_tables(i, n)))
            .collect()
    };

    for (i, pack) in packs.iter().enumerate().filter(|(_, p)| p.is_mod && !p.loose && !needles.is_empty()) {
        let _a = wce_foundation::activity::start(format!("Dependencies: the tables of {}", pack.name));
        'tables: for table in tables {
            for path in vfs.list(&format!("db/{table}/"), "") {
                if !vfs.owners(path).contains(&i) {
                    continue;
                }

                let Ok(bytes) = vfs.read_from(i, path) else { continue };
                for (key, utf8, utf16) in &needles {
                    if contains(&bytes, utf8) || contains(&bytes, utf16) {
                        why.entry(i).or_insert_with(|| format!("{path}: {key}"));
                        break 'tables;
                    }
                }
            }
        }
    }

    out.mods = why.iter().map(|(&i, path)| (packs[i].name.clone(), path.clone())).collect();

    // The packs that load (the release's, the needed mods) win over loose files: one with a shipped path hides it (the release's
    // tiles.pack has the tile database, so a tile's own database never reaches the game loose: a crash on 2026-10-28).
    for (i, pack) in packs.iter().enumerate().filter(|(i, p)| !p.loose && (!p.is_mod || why.contains_key(i))) {
        if let Some(path) = shipped_paths.iter().filter(|p| vfs.owners(p).contains(&i)).min() {
            out.shadowing.push((pack.name.clone(), path.clone()));
        }
    }

    out.overlay.sort();
    out
}

/// The files of the buildings that are in the editor's loose folders (imported ones), which no pack gives the game: their own, what those
/// name, and the table files with their rows.
pub fn loose_buildings(vfs: &Vfs, buildings: &[String]) -> Vec<String> {
    const TABLES: [&str; 2] = ["battlefield_buildings_tables", "models_building_tables"];
    let loose = |path: &str| vfs.owner(path).is_some_and(|i| vfs.packs()[i].loose);
    let mut out = BTreeSet::new();
    let mut queue: Vec<String> = vec![];
    let mut keys = vec![];
    for key in buildings {
        let own = vfs.list(&format!("rigidmodels/buildings/{}/", key.to_lowercase()), "");
        let own: Vec<String> = own.into_iter().filter(|p| loose(p)).map(str::to_owned).collect();
        if !own.is_empty() {
            keys.push(key.to_lowercase());
            queue.extend(own);
        }
    }

    while let Some(path) = queue.pop() {
        if !loose(&path) || !out.insert(path.clone()) {
            continue;
        }

        if followed(&path)
            && let Ok(bytes) = vfs.read(&path)
        {
            queue.extend(asset_paths(&path, &bytes));
        }
    }

    for path in TABLES.iter().flat_map(|t| vfs.list(&format!("db/{t}/"), "")).filter(|p| !keys.is_empty() && loose(p)) {
        let has = |b: Vec<u8>| keys.iter().any(|k| contains(&b, k.as_bytes()));
        if vfs.read(path).is_ok_and(has) {
            out.insert(path.to_owned());
        }
    }

    out.into_iter().collect()
}

/// A pack of the game's release (always loaded) that has a path the launch ships, as (pack, path): its file wins over the loose one (the
/// release's tiles.pack has the tile database). Found without [`needs`]' scan.
pub fn release_shadowing(vfs: &Vfs, shipped: &[(String, Vec<u8>)]) -> Option<(String, String)> {
    let packs = vfs.packs();
    let mut paths: Vec<String> = shipped.iter().map(|(p, _)| normalize(p)).collect();
    paths.sort();
    paths
        .iter()
        .find_map(|p| vfs.owners(p).iter().find(|&&i| !packs[i].is_mod && !packs[i].loose).map(|&i| (packs[i].name.clone(), p.clone())))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// A pack's type from its header (`PFH?` then the type in the low bits of the next u32: 3 mod, 4 movie), if it reads.
pub fn pack_type(path: &Path) -> Option<u32> {
    use std::io::Read;
    let mut h = [0u8; 8];
    std::fs::File::open(path).ok()?.read_exact(&mut h).ok()?;
    (&h[..3] == b"PFH").then(|| u32::from_le_bytes([h[4], h[5], h[6], h[7]]) & 0xf)
}

/// The movie-type packs of `data` that are not the game's (`release`) nor the editor's own (the walls', the Fixes menu's): the game loads them whatever the
/// mod list says, and a stale one shadows the mods' files (the GPU driver crashes of docs/re/game_command_line.md).
pub fn stray_movie_packs(data: &Path, release: &[String]) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(data) else { return vec![] };
    let mut v: Vec<String> = dir
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".pack"))
        .filter(|n| !release.iter().any(|r| r.eq_ignore_ascii_case(n)))
        .filter(|n| {
            ![wce_walls::pack::PROC_PACK, wce_tile_editor::building_effects::VFX_PACK].iter().any(|own| n.eq_ignore_ascii_case(own))
        })
        .filter(|n| pack_type(&data.join(n)) == Some(4))
        .collect();
    v.sort_by_key(|n| n.to_ascii_lowercase());
    v
}

/// Writes the launch pack at `path` for a game (its rpfm key): `files` (path in the packs, bytes), the battle's XML and the marker.
///
/// # Errors
///
/// The pack can't be written.
pub fn write_launch_pack(path: &Path, game: &str, mut files: Vec<(String, Vec<u8>)>, xml: &str) -> Result<(), String> {
    files.retain(|(p, _)| !p.eq_ignore_ascii_case(BATTLE_XML) && !p.eq_ignore_ascii_case(MARKER));
    files.push((BATTLE_XML.to_owned(), xml.as_bytes().to_vec()));
    files.push((MARKER.to_owned(), MARKER_TEXT.to_vec()));
    wce_vfs::mod_pack::write_pack(path, game, files, vec![])
}

/// Removes the launch pack of `data` (a game's data folder; `game` its rpfm key), if there is one and it is the editor's (it has the
/// marker). Returns what was done, `None` when there is no pack.
///
/// # Errors
///
/// A pack of that name without the marker (it is left alone), or it can't be removed (the game has it open).
pub fn remove_launch_pack(data: &Path, game: &str) -> Result<Option<String>, String> {
    let path = data.join(LAUNCH_PACK);
    if !path.is_file() {
        return Ok(None);
    }

    let files = wce_vfs::mod_pack::read_pack_files(&path, game).map_err(|e| format!("{} left in place: {e}", path.display()))?;
    if !files.iter().any(|(p, _)| p.eq_ignore_ascii_case(MARKER)) {
        return Err(format!("{} is not the editor's launch pack: left in place", path.display()));
    }

    std::fs::remove_file(&path).map_err(|e| format!("{} could not be removed: {e}", path.display()))?;
    Ok(Some(format!("removed {}", path.display())))
}

/// Whether a process of that executable runs (`None`: unknown, when the process list can't be read).
pub fn process_running(exe: &str) -> Option<bool> {
    processes_running(&[exe]).map(|r| r[0])
}

/// [`process_running`] for several executables from one process list (`tasklist` takes about 0.2 s; elsewhere `/proc`, where a game run
/// through Proton shows its Windows executable and Steam is its Linux client: `proton::processes_running`).
pub fn processes_running(exes: &[&str]) -> Option<Vec<bool>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("tasklist").args(["/NH", "/FO", "CSV"]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
        let list = String::from_utf8_lossy(&out.stdout).to_lowercase();
        Some(exes.iter().map(|exe| list.contains(&format!("\"{}\"", exe.to_lowercase()))).collect())
    }

    #[cfg(not(windows))]
    {
        crate::proton::processes_running(exes)
    }
}

/// The settings table [`ProtonChoice`] is read from (the Tile tool's, where the settings window keeps it).
pub const PROTON_SETTINGS: &str = "tile";

/// The settings' Proton folder, for a tool that launches the game without the Tile tool's other launch settings.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct ProtonChoice {
    pub launch: ProtonFolder,
}

/// None: the Proton Steam runs the game with.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct ProtonFolder {
    pub proton: Option<PathBuf>,
}

/// Whether the game can be started from `game_dir`: a build the editor starts, no instance running, Steam running.
///
/// # Errors
///
/// It can't: why, for the user.
pub fn preflight(game_dir: &Path, game: &wce_vfs::GameProfile) -> Result<(), String> {
    if !cfg!(windows) && crate::proton::build_of(game_dir, game.exe) == crate::proton::Build::Linux {
        return Err(format!(
            "{} has no {}: a native Linux build, which Launch in game does not start (it starts the Windows build through Proton)",
            game_dir.display(),
            game.exe
        ));
    }

    let running = processes_running(&[game.exe, "steam.exe"]);
    if running.as_ref().is_some_and(|r| r[0]) {
        return Err(format!("{} is running already: close it first (the game refuses a second instance)", game.exe));
    }

    if running.as_ref().is_some_and(|r| !r[1]) {
        return Err("Steam is not running: start it first".to_owned());
    }

    Ok(())
}

/// The longest command line: Windows' limit for a process is 32,767 characters with the executable's path, `cmd`'s (Proton's batch file)
/// 8,191 for a line.
const MAX_COMMAND_LINE: usize = if cfg!(windows) { 32_000 } else { 8_000 };

/// Starts the game with the command line, from its folder: on Windows its executable; elsewhere its Windows build through Proton
/// (`proton::start`: Steam's Proton for the game, else the settings' `proton` folder; `scratch` takes the batch file). Returns what was
/// started, for the log.
///
/// # Errors
///
/// The command line is too long, or the game can't be started (elsewhere than Windows: a native Linux build, or no Proton or prefix).
pub fn start(
    game_dir: &Path,
    game: &wce_vfs::GameProfile,
    command_line: &str,
    proton: Option<&Path>,
    scratch: &Path,
) -> Result<(Child, String), String> {
    let length = command_line.encode_utf16().count();
    if length > MAX_COMMAND_LINE {
        return Err(format!(
            "the game's command line would be {length} characters long, {MAX_COMMAND_LINE} is the most it can be: choose fewer mod packs, \
             or copy some from the Workshop's folders to the data folder"
        ));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = (proton, scratch);
        let path = game_dir.join(game.exe);
        // As one raw string: the game parses `name "arg";` itself, and Rust's quoting would escape the quotes.
        let child = std::process::Command::new(&path)
            .current_dir(game_dir)
            .raw_arg(command_line)
            .spawn()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok((child, path.display().to_string()))
    }

    #[cfg(not(windows))]
    {
        if crate::proton::build_of(game_dir, game.exe) == crate::proton::Build::Linux {
            return Err(format!(
                "{} has no {}: a native Linux build, which Launch in game does not start (it starts the Windows build through Proton)",
                game_dir.display(),
                game.exe
            ));
        }

        let (child, launcher) = crate::proton::start(game_dir, game.exe, command_line, game.steam_app_id, proton, scratch)?;
        Ok((child, format!("{} through {}", game.exe, launcher.proton.display())))
    }
}

/// A launched game: waited for, then its launch pack and staging folder removed (the game's own, whatever game the editor is on then).
pub struct Running {
    pub child: Child,

    /// The game's rpfm key and data folder.
    pub game: &'static str,
    pub data: PathBuf,
    pub staging: PathBuf,
}

impl Running {
    /// What happened when the game has exited (the pack and the staging folder removed), `None` while it runs.
    pub fn poll(&mut self) -> Option<String> {
        let status = match self.child.try_wait() {
            Ok(None) => return None,
            Ok(Some(s)) => format!("the game exited ({s})"),
            Err(e) => format!("the game could not be waited for ({e})"),
        };

        Some(format!("{status}; {}", self.clean_up()))
    }

    /// Removes the launch pack and the staging folder: what was done.
    pub fn clean_up(&self) -> String {
        let pack = match remove_launch_pack(&self.data, self.game) {
            Ok(Some(m)) => m,
            Ok(None) => "no launch pack to remove".to_owned(),
            Err(e) => e,
        };

        let _ = std::fs::remove_dir_all(&self.staging);
        pack
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use wce_vfs::ModSource;

    use super::*;
    use crate::config::{BattleType, Unit};

    fn weather() -> BattleWeather {
        let w = TileWeather {
            file: "weather/rome_atlantic/au/land/day/dry/demo_morning.environment".to_owned(),
            query: BTreeMap::from([
                ("season".to_owned(), "au".to_owned()),
                ("climate".to_owned(), "ROME_Atlantic".to_owned()),
                ("precipitation".to_owned(), "dry,rain".to_owned()),
            ]),
        };
        BattleWeather::from_tile(&w)
    }

    fn attila_config(battle: BattleType) -> LaunchConfig {
        let army = crate::LaunchArmy::default().resolved(&wce_vfs::GameProfile::ATTILA.launch);
        LaunchConfig { battle: Some(battle), ..LaunchConfig::preset(&army) }
    }

    fn xml_of(map: BattleMap, config: &LaunchConfig, facts: &LaunchFacts, zones: &[Zone], sea: &str) -> String {
        battle_xml(&Battle { map, cells: (8, 8), weather: weather(), sea_surface: sea.to_owned(), config, facts, zones })
    }

    /// A unit's position by its script name.
    fn unit_at(x: &str, name: &str) -> [f64; 2] {
        let at = x.find(&format!("script_name=\"{name}\"")).expect("the unit");
        let pos = &x[at..][x[at..].find("<position x=\"").expect("its position") + 13..];
        let xs = pos.split('"').collect::<Vec<_>>();
        [xs[0].parse::<f64>().expect("x"), xs[2].parse::<f64>().expect("y")]
    }

    /// A siege is a settlement battle, the attacker to capture it; a land battle a field battle; the type is the configuration's alone.
    #[test]
    fn the_proton_folder_among_the_other_launch_settings() {
        let read = |t: &str| toml::from_str::<ProtonChoice>(t).expect("settings").launch.proton;
        assert_eq!(read("grid = 3\n[launch]\ndelivery = \"loose\"\nproton = \"/opt/proton\"\n"), Some(PathBuf::from("/opt/proton")));
        assert_eq!(read("grid = 3\n"), None);
    }

    #[test]
    fn the_type_is_the_configurations() {
        let facts = wce_vfs::GameProfile::ATTILA.launch;
        let map = || BattleMap::Tile("terrain/tiles/battle/assembly_kit/x/medium".to_owned());
        let siege = xml_of(map(), &attila_config(BattleType::SettlementStandard), &facts, &[], "");
        let field = xml_of(map(), &attila_config(BattleType::LandNormal), &facts, &[], "");
        assert!(siege.contains("<type>settlement_standard</type>") && siege.contains("<capture_settlement>"), "{siege}");
        assert!(field.contains("<type>land_normal</type>") && !field.contains("<capture_settlement>"), "{field}");
        assert!(!field.contains("fortification") && siege.contains("<fortification_wall_damage>1.00</fortification_wall_damage>"));
    }

    /// A tile with CA's zones: the defender's a square round the centre, the attacker's the map less a hole round it. Each army takes
    /// the zone of its index as it is, its units inside it clear of the edges.
    #[test]
    fn a_tile_alone_takes_its_deployment_zones() {
        let square = |h: f64| vec![[-h, -h], [h, -h], [h, h], [-h, h]];
        let zones = [
            Zone { alliance: 1, polygons: vec![("standard additive", square(200.0)), ("guerrilla exclusion additive", square(300.0))] },
            Zone { alliance: 0, polygons: vec![("standard additive", square(1100.0)), ("standard subtractive", square(400.0))] },
        ];
        let mut c = attila_config(BattleType::LandNormal);
        c.defenders[0].units.push(Unit::new("att_rom_legio_comitatenses"));
        let map = BattleMap::Tile("terrain/tiles/battle/assembly_kit/x/battlefield".to_owned());
        let x = xml_of(map, &c, &wce_vfs::GameProfile::ATTILA.launch, &zones, "");
        assert!(x.contains("<boundary type='standard subtractive'>\n\t\t\t\t\t<position x='-400' y='-400'/>"));
        assert!(!x.contains("y='952'"), "a whole-tile area was written");
        for name in ["wce_d1_1", "wce_d1_2"] {
            let d = unit_at(&x, name);
            assert!(d[0].abs() <= 175.0 && d[1].abs() <= 175.0, "{name} at {d:?}");
        }

        let a = unit_at(&x, "wce_a1_1");
        assert!(a[0].abs().max(a[1].abs()) >= 425.0, "the attacker at {a:?}");
    }

    /// A third side (gate G7b): alliance 2, its zone index 2, the tile's zone of that `alliance_id`, its units in it; a plain side.
    #[test]
    fn a_further_side_takes_its_own_zone() {
        let corner = |x: f64, y: f64| vec![[x, y], [x + 140.0, y], [x + 140.0, y + 140.0], [x, y + 140.0]];
        let zones = [
            Zone { alliance: 0, polygons: vec![("standard additive", corner(75.0, 75.0))] },
            Zone { alliance: 1, polygons: vec![("standard additive", corner(-215.0, -215.0))] },
            Zone { alliance: 2, polygons: vec![("standard additive", corner(-215.0, 75.0))] },
        ];
        let mut c = attila_config(BattleType::LandNormal);
        c.others = vec![crate::config::OtherSide { armies: vec![c.attackers[0].clone()] }];
        c.others[0].armies[0].faction = "att_fact_franci".to_owned();
        let x = xml_of(BattleMap::Tile("t".to_owned()), &c, &wce_vfs::GameProfile::ATTILA.launch, &zones, "");
        let (_, third) = x.split_once("<alliance id=\"2\">").unwrap();
        let third = &third[..third.find("</alliance>").unwrap()];
        assert!(third.contains("<faction>att_fact_franci</faction>"));
        assert!(third.contains("<deployment_area_alliance_index>2</deployment_area_alliance_index>"));
        assert!(third.contains("<position x='-215' y='75'/>"), "its zone: {third}");
        assert!(!third.contains("starting_tickets") && !third.contains("deploys_first") && !third.contains("capture_settlement"));
        let u = unit_at(&x, "wce_s3_1_1");
        assert!((-215.0..=-75.0).contains(&u[0]) && (75.0..=215.0).contains(&u[1]), "the third side's unit at {u:?}");
        assert_eq!(x.matches("<alliance id=").count(), 3);
    }

    /// Twenty units and two armies in a small zone: each in it, a unit's spacing from the others.
    #[test]
    fn units_in_a_zone_do_not_overlap() {
        let square = |h: f64| vec![[-h, -h], [h, -h], [h, h], [-h, h]];
        let zones = [Zone { alliance: 1, polygons: vec![("standard additive", square(250.0))] }];
        let mut c = attila_config(BattleType::LandNormal);
        c.defenders[0].units = vec![Unit::new("att_rom_legio_comitatenses"); 12];
        c.defenders.push(crate::config::Army { faction: "att_fact_eastern_roman_empire".to_owned(), ..c.defenders[0].clone() });
        c.defenders[1].units.truncate(8);
        let x = xml_of(BattleMap::Tile("t".to_owned()), &c, &wce_vfs::GameProfile::ATTILA.launch, &zones, "");
        let at: Vec<[f64; 2]> =
            (1..=12).map(|i| unit_at(&x, &format!("wce_d1_{i}"))).chain((1..=8).map(|i| unit_at(&x, &format!("wce_d2_{i}")))).collect();
        for (i, a) in at.iter().enumerate() {
            assert!(a[0].abs() <= 225.0 && a[1].abs() <= 225.0, "unit {i} outside the zone at {a:?}");
            for b in &at[i + 1..] {
                assert!(wce_siege::raster::dist(*a, *b) >= UNIT_GAP, "{a:?} and {b:?} overlap");
            }
        }
    }

    #[test]
    fn coastal_sets() {
        for set in ["sea", "sea_coast", "sea_coast_landing", "settlement_western_ports", "river_mouth_shallow"] {
            assert!(coastal_set(set), "{set}");
        }

        for set in ["river", "river_crossing", "settlement_western_cities", "plains", "lakes"] {
            assert!(!coastal_set(set), "{set}");
        }
    }

    #[test]
    fn tile_battle_as_tested() {
        let facts = wce_vfs::GameProfile::ATTILA.launch;
        let mut c = attila_config(BattleType::LandNormal);
        c.skip_deployment = true;
        let x = xml_of(BattleMap::Tile("terrain/tiles/battle/plains/8x8/8x8_aa".to_owned()), &c, &facts, &[], "");
        assert!(x.contains("<name>terrain/tiles/battle/plains/8x8/8x8_aa</name>"));
        assert!(!x.contains("tile_map_position"));
        assert!(x.contains("<type>land_normal</type>"));
        assert!(x.contains("<playable_area dimension=\"1802\">"));
        assert!(x.contains("<position x='-952' y='-952'/>"));
        assert!(x.contains("<position x=\"0\" y=\"-410\"/>") && x.contains("<position x=\"0\" y=\"410\"/>"));
        assert!(x.contains("<season>Autumn</season>"));
        assert!(!x.contains("<Climate>") && !x.contains("<Season>"), "the game reads neither");
        assert!(x.contains("<precipitation_type>dry</precipitation_type>"), "a filter of several values is 'any'");
        assert!(x.contains("<faction>att_fact_western_roman_empire</faction>") && x.contains("<unit_type type=\"att_nor_saxon_spears\"/>"));
        assert!(
            x.contains("<deployment_area_alliance_index>1</deployment_area_alliance_index>")
                && x.contains("<battlefield_owner_alliance_index>")
        );
        assert_eq!(x.matches("<alliance id=").count(), 2);
        assert!(!x.contains("sea_surface_name"), "no sea surface given: none written");
        assert!(x.contains("<skip_deployment>"));
        assert!(
            !xml_of(BattleMap::Tile("t".to_owned()), &attila_config(BattleType::LandNormal), &facts, &[], "").contains("<skip_deployment>")
        );
    }

    #[test]
    fn every_type_writes_its_own() {
        let facts = wce_vfs::GameProfile::ATTILA.launch;
        let map = || BattleMap::Position { map: "terrain/battles/main_attila_map/".to_owned(), x: 0.5, y: 0.5 };
        for t in BattleType::ALL {
            let mut c = attila_config(t);
            c.tile_upgrades = vec!["escalation1".to_owned()];
            c.attackers[0].assault_equipment = vec![crate::config::Equipment { key: "battering_ram_heavy".to_owned(), count: 1 }];
            let x = xml_of(map(), &c, &facts, &[], "");
            assert!(x.contains(&format!("<type>{}</type>", t.xml_type())), "{t:?}");
            assert_eq!(x.contains("<capture_settlement>"), t.settlement(), "{t:?}");
            assert_eq!(x.contains("<tile_upgrade>escalation1"), t.settlement(), "{t:?}");
            assert_eq!(x.contains("battering_ram_heavy"), t.walled(), "{t:?}");
        }
    }

    #[test]
    fn player_attacking_puts_the_attackers_in_alliance_0() {
        let facts = wce_vfs::GameProfile::ATTILA.launch;
        let mut c = attila_config(BattleType::SettlementStandard);
        c.player = crate::config::Player::Attackers;
        let map = BattleMap::Position { map: "terrain/battles/main_attila_map/".to_owned(), x: 310.0 / 2032.0, y: 324.0 / 1437.0 };
        let x = xml_of(map, &c, &facts, &[], "");
        let (first, second) = x.split_once("<alliance id=\"1\">").unwrap();
        assert!(first.contains("<alliance id=\"0\">") && first.contains(&format!("<faction>{}</faction>", c.attackers[0].faction)));
        assert!(first.contains("<deployment_area_alliance_index>0</deployment_area_alliance_index>") && first.contains("<deploys_first>"));
        assert!(first.contains("<capture_settlement>") && !first.contains("<starting_tickets>"));
        assert!(second.contains(&format!("<faction>{}</faction>", c.defenders[0].faction)));
        assert!(
            second.contains("<deployment_area_alliance_index>1</deployment_area_alliance_index>") && second.contains("<starting_tickets>")
        );
        assert!(x.contains("<timeout_winning_alliance_index>1</timeout_winning_alliance_index>"));
        assert!(x.contains("<battlefield_owner_alliance_index>1</battlefield_owner_alliance_index>"));
    }

    #[test]
    fn rome2_battle_has_its_keys_and_not_attilas_elements() {
        let game = &wce_vfs::GameProfile::ROME_2;
        let army = crate::LaunchArmy { tile_upgrades: "level1".to_owned(), ..crate::LaunchArmy::default() }.resolved(&game.launch);
        let c = LaunchConfig { battle: Some(BattleType::SettlementStandard), ..LaunchConfig::preset(&army) };
        let map = BattleMap::Position { map: format!("{}/", game.campaign_battle_map), x: 0.5, y: 0.5 };
        let x = xml_of(map, &c, &game.launch, &[], "");
        assert!(x.contains("<faction>rom_rome</faction>") && x.contains("<unit_type type=\"Rom_Hastati\"/>"));
        assert!(x.contains("<faction>rom_suebi</faction>") && x.contains("<unit_type type=\"Ger_Spear_Levy\"/>"));
        assert!(x.contains("<subculture>sc_rom_roman</subculture>") && x.contains("<name>terrain/battles/main_rome_map/</name>"));
        assert!(
            !x.contains("deployment_area_alliance_index") && !x.contains("battlefield_owner_alliance_index") && !x.contains("tile_upgrade")
        );
        assert!(!x.contains("fortification"), "untested in Rome 2");
    }

    /// The golden XMLs of each battle type (tests/golden/): the gates' elements (docs/re/battle_xml.md) as the editor writes them. A change
    /// to one is a change to what was tested in game. `WCE_BLESS=1` rewrites them.
    #[test]
    fn golden_xmls() {
        use crate::config::Equipment;
        let facts = wce_vfs::GameProfile::ATTILA.launch;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
        let londinium = || BattleMap::Position { map: "terrain/battles/main_attila_map/".to_owned(), x: 310.0 / 2032.0, y: 324.0 / 1437.0 };

        // A land battle on a tile alone (gate G0d's elements), two armies a side (G1), experience (G9).
        let mut land = attila_config(BattleType::LandNormal);
        land.defenders[0].units.extend([Unit { key: "att_rom_legio_comitatenses".to_owned(), experience: 9 }]);
        land.attackers.push(crate::config::Army {
            faction: "att_fact_franci".to_owned(),
            units: vec![Unit::new("att_ger_frankish_warband"); 10],
            ..Default::default()
        });

        // A siege of a settlement tile alone, as its custom battle map, at its first escalation (G3x).
        let mut alone = attila_config(BattleType::SettlementStandard);
        alone.tile_upgrades = vec!["escalation1".to_owned()];

        // A siege at a placement with every extra: equipment (G5e), wall artillery (G6), the walls (G4b), intact defences, boiling oil.
        let mut siege = attila_config(BattleType::SettlementStandard);
        siege.tile_upgrades = vec!["level1".to_owned(), "escalation3".to_owned()];
        siege.defences.boiling_oil = true;
        siege.attackers[0].assault_equipment = vec![
            Equipment { key: "battering_ram_heavy".to_owned(), count: 1 },
            Equipment { key: "siege_tower_8m_medium".to_owned(), count: 1 },
            Equipment { key: "siege_ladder_8m".to_owned(), count: 2 },
        ];
        siege.defenders[0].wall_artillery = vec![Unit::new("att_rom_onager_bastion"); 2];

        // A land battle at a coast tile's placement, with the sea surface (G8; the old *Coastal* type, not `coastal_battle`).
        let coastal = attila_config(BattleType::LandNormal);
        let coast = BattleMap::Position { map: "terrain/battles/main_attila_map/".to_owned(), x: 0.300689, y: 0.049408 };

        let cases = [
            ("land_tile_alone.xml", xml_of(BattleMap::Tile("terrain/tiles/battle/plains/8x8/8x8_aa".to_owned()), &land, &facts, &[], "")),
            ("siege_tile_alone.xml", xml_of(BattleMap::Tile("terrain/battles/wce_launch_siege/".to_owned()), &alone, &facts, &[], "")),
            ("siege_placement.xml", xml_of(londinium(), &siege, &facts, &[], "")),
            ("coastal_placement.xml", xml_of(coast, &coastal, &facts, &[], "wind_level_0")),
        ];
        let bless = std::env::var_os("WCE_BLESS").is_some();
        for (name, x) in cases {
            let path = dir.join(name);
            if bless {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &x).unwrap();
                continue;
            }

            let want = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e} (WCE_BLESS=1 writes it)", path.display()));
            assert_eq!(x, want.replace("\r\n", "\n"), "{name} changed");
        }
    }

    #[test]
    fn settlement_position() {
        let mut c = attila_config(BattleType::SettlementStandard);
        c.tile_upgrades = vec!["level1".to_owned(), "escalation3".to_owned()];
        let map = BattleMap::Position { map: "terrain/battles/main_attila_map/".to_owned(), x: 310.0 / 2032.0, y: 324.0 / 1437.0 };
        let x = xml_of(map, &c, &wce_vfs::GameProfile::ATTILA.launch, &[], "wind_level_2");
        assert!(x.contains("</fortification_wall_breaches>\n\t<sea_surface_name>wind_level_2</sea_surface_name>\n\t<weather>"));
        assert!(x.contains("<tile_map_position x=\"0.152559\" y=\"0.225470\">/</tile_map_position>"));
        assert!(x.contains("<type>settlement_standard</type>") && x.contains("<capture_settlement>"));
        assert!(x.contains("<tile_upgrade>level1</tile_upgrade>\n\t\t<tile_upgrade>escalation3</tile_upgrade>"));
    }

    /// A mod pack in the data folder.
    fn in_data(name: &str) -> ModPack {
        ModPack::new(name, ModSource::Data(PathBuf::from("data")))
    }

    #[test]
    fn command_line_names_the_folders_of_workshop_mods_first() {
        let item = |id: u64| ModSource::Workshop(id, PathBuf::from(format!(r"D:\Steam\steamapps\workshop\content\779340\{id}")));
        let mods = [ModPack::new("b.pack", item(22)), in_data("a.pack"), ModPack::new("c.pack", item(22)), ModPack::new("d.pack", item(3))];
        assert_eq!(
            command_line(&Delivery::Pack, &mods),
            "add_working_directory \"D:/Steam/steamapps/workshop/content/779340/22\"; \
             add_working_directory \"D:/Steam/steamapps/workshop/content/779340/3\"; mod \"wce_launch.pack\"; mod \"b.pack\"; mod \"a.pack\"; \
             mod \"c.pack\"; mod \"d.pack\"; show_frontend_movies false; game_startup_mode battle script/wce/wce_launch.xml;"
        );
    }

    #[test]
    fn command_line_puts_the_launch_pack_first() {
        let c = command_line(&Delivery::Pack, &[in_data("tdd_pack1_main_v1.1.0.pack"), in_data("wce_launch.pack")]);
        assert_eq!(
            c,
            "mod \"wce_launch.pack\"; mod \"tdd_pack1_main_v1.1.0.pack\"; show_frontend_movies false; game_startup_mode battle script/wce/wce_launch.xml;"
        );
    }

    #[test]
    fn command_line_of_loose_files() {
        let c = command_line(&Delivery::Loose(PathBuf::from(r"C:\out\launch\a1\game\")), &[in_data("tdd_pack4_models_v1.1.0.pack")]);
        assert_eq!(
            c,
            "mod \"tdd_pack4_models_v1.1.0.pack\"; add_working_directory \"C:/out/launch/a1/game/\"; show_frontend_movies false; game_startup_mode battle script/wce/wce_launch.xml;"
        );
    }

    #[test]
    fn command_line_of_loose_files_under_proton() {
        let c = command_line(&Delivery::Loose(PathBuf::from("/home/u/out/launch/a1/game/")), &[]);
        assert!(c.contains("add_working_directory \"Z:/home/u/out/launch/a1/game/\";"));
    }

    #[test]
    fn launch_pack_round_trip_and_marker() {
        let dir = std::env::temp_dir().join(format!("wce_launch_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pack = dir.join(LAUNCH_PACK);
        write_launch_pack(&pack, "attila", vec![("terrain/tiles/battle/x/y/z/tile.data".to_owned(), vec![1, 2, 3])], "<battle/>").unwrap();
        assert_eq!(pack_type(&pack), Some(3));
        assert!(stray_movie_packs(&dir, &[]).is_empty());
        assert!(remove_launch_pack(&dir, "attila").unwrap().is_some());
        assert!(!pack.exists());

        // A pack of that name without the marker is left alone.
        wce_vfs::mod_pack::write_pack(&pack, "attila", vec![("a/b.txt".to_owned(), vec![0])], vec![]).unwrap();
        assert!(remove_launch_pack(&dir, "attila").is_err());
        assert!(pack.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
