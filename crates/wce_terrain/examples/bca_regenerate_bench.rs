//! What replacing a map's generated battle catchment areas costs, step by step (docs/plans/terrain_battle_finish.md): the
//! generator, the removal of all the old entities, and the plan of what differs, done and made again (nothing must be left to do).
//!
//!   cargo run --release -p wce_terrain --example bca_regenerate_bench -- <kit raw_data/terrain> <map> <bca_generation_spec.xml>

use std::path::PathBuf;
use std::time::Instant;

use wce_terrain::bca::plan::{Fate, Made, Plan, Scope};
use wce_terrain::bca::{Bca, Spec, cell_instances, generate, load_masks, procedural, terry_xml};
use wce_terrain::terry::TerryProject;
use wce_tile::battle_map::kit_battle_field;
use wce_tile::battle_map::tile_db::TileDatabase;

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    println!("{what}: {:.3} s", t.elapsed().as_secs_f64());
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [terrain, map, spec] = &a[..] else {
        eprintln!("bca_regenerate_bench <kit raw_data/terrain> <map> <bca_generation_spec.xml>");
        std::process::exit(2);
    };

    let terrain = PathBuf::from(terrain);
    let folder = terrain.join("battles").join(map);
    let bytes = std::fs::read(folder.join(format!("{map}.terry"))).expect("the .terry");
    let project = timed("parse", || TerryProject::parse(bytes).expect("a project"));
    let old = procedural(&project);
    println!("{} entities, {} generated areas", project.entities.len(), old.len());

    let spec = Spec::parse(&std::fs::read(spec).expect("the spec"));
    let db = TileDatabase::load(&terrain.join("tiles/battle/_tile_database")).expect("tile database");
    let (w, h, field) = timed("fill", || kit_battle_field(&db, &folder).expect("the map"));
    let raw = terrain.parent().map(PathBuf::from).into_iter().collect::<Vec<_>>();
    let masks = timed("masks", || load_masks(&db, &field, &raw));
    let all = timed("generate", || generate(&spec, &db, w, h, &field, &masks));
    let kept: Vec<&Bca> = all.iter().filter(|b| !spec.delete_invalid || b.errors.is_empty()).collect();
    println!("{} areas made, {} kept", all.len(), kept.len());
    let (xml, _) = timed("their xml", || terry_xml(&spec, &kept, w, h, project.next_id(), &|_, _| 0.0));
    let mut p = project.clone();
    timed("insert all", || p.insert_entities(&xml).expect("inserted"));

    let mut p = project.clone();
    timed(&format!("remove {} areas", old.len()), || p.remove_entities(&old).expect("removed"));

    let made = Made { cells: timed("cells", || cell_instances(&db, w, h, &field)), spec, w, h, bcas: all };
    let plan = timed("plan", || Plan::new(&project, &made, &Scope::All));
    for f in [Fate::New, Fate::Changed, Fate::Gone, Fate::LeftOut, Fate::Protected, Fate::Same] {
        println!("  {f:?}: {}", plan.count(f));
        for r in plan.of(f).iter().take(6) {
            println!("    {} ({}) at {:?}: {}", r.name, r.kind, r.at, r.note);
        }
    }

    let mut p = project.clone();
    timed("apply", || plan.apply(&mut p, &made, &|_, _| 0.0).expect("applied"));
    let again = timed("plan again", || Plan::new(&p, &made, &Scope::All));
    println!("changes left: {}", again.changes());
    for f in [Fate::New, Fate::Changed, Fate::Gone] {
        for r in again.of(f).iter().take(6) {
            println!("  {f:?} {} ({}) at {:?}: {}", r.name, r.kind, r.at, r.note);
        }
    }
}
