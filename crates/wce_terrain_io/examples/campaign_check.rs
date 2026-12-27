//! Every campaign reader the Terrain tool shows a campaign map's start with, over one map, as a digest a reader: how many lines its
//! result has written out and their hash. Two runs of the same files must print the same (`scripts/gates.sh` runs it; a refactor of a
//! reader is compared with the run before it). Fails when a reader does.
//!
//!   cargo run --release -p wce_terrain_io --example campaign_check -- <game dir> <map, e.g. main_attila_map> [dump dir]
//!
//! `WCE_MODS=<a.pack,b.pack>` mounts mod packs over the game's; `[dump dir]` also writes each result out (`<reader>.txt`), to diff two
//! runs that differ. The factions read are the default one, the first and the last of the campaign's list.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Debug;
use std::path::{Path, PathBuf};

use wce_terrain_io::attila::{characters, cities, overlay, roads, shroud, start};
use wce_vfs::{Config, GameProfile, Vfs};

/// The digests printed, and where the results are written out.
struct Report {
    dump: Option<PathBuf>,
    failed: usize,
}

impl Report {
    fn lines(&self, name: &str, lines: &[String]) {
        let hash = lines
            .iter()
            .flat_map(|l| l.bytes().chain([b'\n']))
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        println!("{name:<44} {:>8} lines  {hash:016x}", lines.len());
        if let Some(dir) = &self.dump {
            std::fs::write(dir.join(format!("{}.txt", name.replace([' ', '/'], "_"))), lines.join("\n")).expect("dump");
        }
    }

    fn take<T>(&mut self, name: &str, r: Result<T, String>) -> Option<T> {
        r.map_err(|e| {
            println!("{name:<44} FAILED: {e}");
            self.failed += 1;
        })
        .ok()
    }
}

fn each<T: Debug>(items: impl IntoIterator<Item = T>) -> Vec<String> {
    items.into_iter().map(|i| format!("{i:?}")).collect()
}

/// A map's entries in the keys' order.
fn sorted<K: Debug + Ord, V: Debug>(m: &HashMap<K, V>) -> Vec<String> {
    each(m.iter().collect::<BTreeMap<_, _>>())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game_dir, map) = (Path::new(&a[0]), a[1].as_str());
    let dump = a.get(2).map(PathBuf::from);
    if let Some(d) = &dump {
        std::fs::create_dir_all(d).expect("dump dir");
    }

    let game = GameProfile::from_env().clone();
    let schema =
        rpfm_lib::schema::Schema::load(&wce_foundation::settings::rpfm_schema_path(&game).expect("an rpfm schema"), None).expect("schema");
    let mut cfg = Config::new(game_dir, game);
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Vfs::mount(&cfg).expect("vfs");
    assert!(vfs.missing_mods().is_empty(), "mod packs not found: {:?}", vfs.missing_mods());
    let list = |p: &str| vfs.list(p, "").iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let read = |p: &str| vfs.read(p).ok();
    let startpos = |p: &str| vfs.read(p).ok().or_else(|| std::fs::read(game_dir.join("data").join(p)).ok());

    let mut out = Report { dump, failed: 0 };
    let started = start::find(&schema, map, &list, &read, &startpos).expect("the map's start");
    let map_data = read(&format!("campaign_maps/{map}/map_data.esf")).expect("map_data.esf");
    println!("{map}: campaign {}, startpos {} bytes, map_data {} bytes", started.campaign, started.startpos.len(), map_data.len());

    let display = cities::DisplayTables::read(&schema, &list, &read);
    if let Some(c) = out.take("cities", cities::read(&map_data, &started.startpos, &display)) {
        out.lines("cities world", &[format!("{:?} {:?} {:?}", c.world, c.grid, c.model_scale)]);
        out.lines("cities slots", &each(&c.slots));
        out.lines("cities aqueducts", &each(&c.aqueducts));
        out.lines("cities sprawl", &each(&c.sprawl));
        out.lines("cities hexes", &sorted(&c.hexes));
        out.lines("cities owners", &sorted(&c.owners));
        out.lines("cities notes", &c.notes);
    }

    let upgrades = read("terrain/tiles/campaign/tile_upgrades.xml").expect("tile_upgrades.xml");
    let dynamic = read(&format!("campaign_maps/{map}/dynamic_resources.esf"));
    let ppd = read(&format!("campaign_maps/{map}/pathfinding.ppd"));
    let tables = roads::RoadTables::read(&schema, &started.campaign, &list, &read);
    let r = roads::read(&map_data, &started.startpos, &upgrades, &tables, dynamic.as_deref(), ppd.as_deref());
    if let Some(r) = out.take("roads", r) {
        let hexes = (0..r.hex.h).flat_map(|y| (0..r.hex.w).map(move |x| (x, y)));
        out.lines("roads hexes", &each(hexes.map(|c| (c, r.hex.region(c), r.hex.road(c)))));
        out.lines("roads regions", &each(r.hex.regions.iter().zip(&r.values).zip(&r.levels)));
        out.lines("roads roads", &each(r.roads.iter().flatten()));
        out.lines("roads farms", &each(&r.farms));
        // The map cells the hexes' centres lie in (any map size shows them).
        out.lines("roads events", &each(r.upgrade_events((1016, 720))));
        let start = (r.hex.world, r.areas_on, r.areas_off, r.start_season, r.climate_stage, &r.notes);
        out.lines("roads start", &[format!("{start:?}")]);
        // The cell at each point of a grid over the world and past its edges.
        let (w, h) = r.hex.world;
        let points = (-2..=402).flat_map(|y| (-2..=402).map(move |x| (w * f64::from(x) / 400.0, h * f64::from(y) / 400.0)));
        out.lines("roads cell_at", &each(points.map(|(x, y)| r.hex.cell_at(x, y))));
    }

    if let Some(c) = out.take("characters", characters::read(&started.startpos)) {
        out.lines("characters", &each(&c.characters));
        out.lines("characters forces", &sorted(&c.forces));
        out.lines("characters shown", &each(c.on_map().map(|c| c.id)));
        out.lines("characters settlement cells", &each(c.settlement_cells.iter().collect::<BTreeSet<_>>()));
    }

    let factions = out.take("factions", overlay::factions(&schema, map, &list, &read, &startpos));
    let Some((infos, default)) = factions else { std::process::exit(1) };
    out.lines("factions", &each(&infos));
    let picks: BTreeSet<&str> = default
        .iter()
        .map(String::as_str)
        .chain(infos.first().map(|i| i.key.as_str()))
        .chain(infos.last().map(|i| i.key.as_str()))
        .collect();
    for f in picks {
        let name = format!("overlay {f}");
        if let Some(o) = out.take(&name, overlay::read(&schema, map, Some(f), false, &list, &read, &startpos)) {
            out.lines(&format!("{name} grid"), &[format!("{:?} {:?} {:?} {:?}", o.campaign, o.grid, o.colw, o.radius)]);
            out.lines(&format!("{name} borders"), &each(&o.borders));
            out.lines(&format!("{name} trade"), &each(&o.trade_routes));
            out.lines(&format!("{name} notes"), &o.notes);
        }

        let name = format!("shroud {f}");
        if let Some(s) = out.take(&name, shroud::read(&schema, map, Some(f), &list, &read, &startpos)) {
            let head = (&s.campaign, s.width, s.height, s.content, s.padding, s.world);
            out.lines(&format!("{name} size"), &[format!("{head:?}")]);
            out.lines(&format!("{name} pixels"), &each(s.pixels.chunks(s.width.max(1))));
            out.lines(&format!("{name} visible"), &each(&s.visible));
            out.lines(&format!("{name} notes"), &s.notes);
        }
    }

    println!("{} readers failed", out.failed);
    std::process::exit(i32::from(out.failed > 0));
}
