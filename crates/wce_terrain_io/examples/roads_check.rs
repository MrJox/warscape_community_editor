//! A campaign's roads and farmland at its start (`wce_terrain_io::attila::roads`): the map's `pathfinding.ppd` (read to its end and
//! written back), its roads at each level, the farmland a new campaign seeds, and the tiles both swap on the kit's map against the
//! editor's older rules (per-region road levels capped at 1, every cell of a reached area farmed); whether the settlements' cells lie
//! in their own region (`HEX_MAP_DATA`'s region field).
//!
//!   cargo run -p wce_terrain_io --example roads_check -- <game dir> <campaign, e.g. main_attila> <map, e.g. main_attila_map> [region filter]
//!
//! The kit's map (`assembly_kit/raw_data/terrain/campaigns/<map>`) gives the tile counts when the game folder has it.

use wce_terrain_io::attila::cities::{DisplayTables, read as read_cities};
use wce_terrain_io::attila::pathfinding::Pathfinding;
use wce_terrain_io::attila::roads::{CampaignRoads, RoadTables, dynamic_resources, read, region_buildings};
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(&a[0], game.clone());
    cfg.mod_packs = Some(vec![]);
    let vfs = Vfs::mount(&cfg).expect("vfs");
    let (campaign, map) = (&a[1], &a[2]);
    let filter = a.get(3).cloned().unwrap_or_default();
    let schema =
        rpfm_lib::schema::Schema::load(&wce_foundation::settings::rpfm_schema_path(&game).expect("an rpfm schema"), None).expect("schema");
    let list = |p: &str| vfs.list(p, "").iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let read_vfs = |p: &str| vfs.read(p).ok().map(|b| b.to_vec());
    let tables = RoadTables::read(&schema, campaign, &list, &read_vfs);
    println!("thresholds {:?}; {} buildings with a road value", tables.thresholds, tables.values.len());
    let map_data = vfs.read(&format!("campaign_maps/{map}/map_data.esf")).expect("map_data.esf");
    let startpos =
        std::fs::read(std::path::Path::new(&a[0]).join(format!("data/campaigns/{campaign}/startpos.esf"))).expect("startpos.esf");
    let upgrades = vfs.read("terrain/tiles/campaign/tile_upgrades.xml").expect("tile_upgrades.xml");
    let dynamic = vfs.read(&format!("campaign_maps/{map}/dynamic_resources.esf")).ok();

    // The ppd: read to its end, written back the same, its edges on the hex map's roads.
    let ppd_bytes = vfs.read(&format!("campaign_maps/{map}/pathfinding.ppd")).ok();
    match ppd_bytes.as_deref().map(Pathfinding::read) {
        None => println!("pathfinding.ppd: none"),
        Some(Err(e)) => println!("pathfinding.ppd: {e}"),
        Some(Ok(p)) => {
            let edges: usize = p.roads.iter().map(|r| r.edges.len()).sum();
            let pairs: usize = p.roads.iter().map(|r| r.pairs.len()).sum();
            println!(
                "pathfinding.ppd: {} bytes, version {}, {} regions, {} x {}, roads at byte {}: {} roads, {pairs} region pairs, {edges} edges, {} restrictions; \
                 written back the same: {}",
                ppd_bytes.as_ref().map_or(0, Vec::len),
                p.version,
                p.regions.len(),
                p.width,
                p.height,
                p.roads_offset(),
                p.roads.len(),
                p.restrictions,
                p.to_bytes() == *ppd_bytes.as_ref().expect("bytes")
            );
        }
    }

    let roads = read(&map_data, &startpos, &upgrades, &tables, dynamic.as_deref(), ppd_bytes.as_deref()).expect("roads");
    if let Some(r) = &roads.roads {
        let cells: std::collections::HashSet<(u32, u32)> = r.iter().flat_map(|r| r.cells.iter().copied()).collect();
        let on_road = cells.iter().filter(|&&c| c.0 < roads.hex.w && c.1 < roads.hex.h && roads.hex.road(c) != 0).count();
        println!("ppd road cells {}, with road edges in HEX_MAP_DATA {on_road}; roads a level {:?}", cells.len(), roads.level_counts());
        let mut values: Vec<String> = r.iter().take(8).map(|r| format!("{} -> {}", r.value, r.level)).collect();
        values.dedup();
        println!("  first roads' value -> level: {values:?}");
    }

    // The farmland seeded against every cell of the areas reached.
    let buildings = region_buildings(&startpos).expect("buildings");
    let areas = dynamic.as_deref().map(|d| dynamic_resources(d).expect("areas")).unwrap_or_default();
    let reached: Vec<_> = areas
        .iter()
        .filter(|a| {
            let best = roads
                .hex
                .regions
                .get(a.region)
                .and_then(|r| buildings.get(r))
                .into_iter()
                .flatten()
                .filter_map(|b| tables.chain_levels.get(b).filter(|(sc, _)| *sc == a.superchain).map(|(_, l)| *l))
                .max();
            best.is_some_and(|l| l >= a.level)
        })
        .collect();
    let all_cells: Vec<((u32, u32), String)> =
        reached.iter().flat_map(|a| a.cells().map(|(c, r)| ((u32::from(c), u32::from(r)), a.group.clone()))).collect();
    let lists: usize = areas.iter().map(|a| a.lists.len()).sum();
    println!(
        "farmland: {} areas, {lists} cell lists; {} resources seeded ({} areas reached by the older rule, {} cells), {} cells farmed",
        areas.len(),
        roads.areas_on,
        reached.len(),
        all_cells.len(),
        roads.farms.len()
    );

    // The tiles on the kit's map, now and by the older rules.
    let kit = std::path::Path::new(&a[0]).join("assembly_kit/raw_data");
    let db = wce_tile::battle_map::tile_db::TileDatabase::load(&kit.join("terrain/tiles/campaign/_tile_database"));
    match db.and_then(|db| wce_tile::battle_map::load_kit_map(&db, &kit.join(format!("terrain/campaigns/{map}")))) {
        Err(e) => println!("no kit map: {e}"),
        Ok(placed) => {
            let (_, n, f) = roads.apply(&placed);
            let older = CampaignRoads { roads: None, farms: all_cells, ..roads.clone() };
            let (_, n0, f0) = older.apply(&placed);
            println!("tiles: {n} road tiles upgraded, {f} farmland (older rules: {n0} road, {f0} farmland)");
        }
    }

    println!(
        "hex {} x {}, {} regions; regions a level by the older rule {:?}",
        roads.hex.w,
        roads.hex.h,
        roads.hex.regions.len(),
        CampaignRoads { roads: None, ..roads.clone() }.level_counts()
    );
    for (i, key) in roads.hex.regions.iter().enumerate() {
        if !filter.is_empty() && key.contains(&filter) {
            println!("  {i} {key}: value {} older level {}", roads.values[i], roads.levels[i]);
            for bl in buildings.get(key).into_iter().flatten() {
                println!("      {bl}: {:?}", tables.chain_levels.get(bl));
            }
        }
    }

    // The settlements' main slots: in their own region?
    let tables = DisplayTables::read(&schema, &list, &read_vfs);
    let cities = read_cities(&map_data, &startpos, &tables).expect("cities");
    let (mut same, mut other) = (0, vec![]);
    for s in cities.slots.iter().filter(|s| s.index == 0) {
        let got = roads.hex.cell_at(s.world.0, s.world.1).map(|c| roads.hex.regions[usize::from(roads.hex.region(c))].clone());
        if got.as_deref() == Some(s.region.as_str()) { same += 1 } else { other.push(format!("{} in {got:?}", s.region)) }
    }

    println!("main slots in their own region {same}, elsewhere {}: {:?}", other.len(), other.iter().take(6).collect::<Vec<_>>());
}
