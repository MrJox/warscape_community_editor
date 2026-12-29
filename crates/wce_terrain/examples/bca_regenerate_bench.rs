//! What replacing a map's generated battle catchment areas costs, step by step (docs/plans/terrain_battle_finish.md, Phase 0): the
//! generator, the removal of the old entities for growing numbers of them, and the removal's parts alone.
//!
//!   cargo run --release -p wce_terrain --example bca_regenerate_bench -- <kit raw_data/terrain> <map> <bca_generation_spec.xml>

use std::path::PathBuf;
use std::time::Instant;

use wce_terrain::bca::{Bca, Spec, generate, load_masks, procedural, terry_xml};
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

    for n in [50, 100, 200] {
        let mut p = project.clone();
        let ids = &old[..n.min(old.len())];
        timed(&format!("remove {} areas", ids.len()), || p.remove_entities(ids).expect("removed"));
    }

    // The parts of a removal, for all of them: the lookups in a list, and the text cut in one go.
    let gone = project.with_descendants(old.iter().copied());
    let list: Vec<u64> = gone.iter().copied().collect();
    timed(&format!("look {} ids up in a list", list.len()), || {
        println!("  {} found", list.iter().filter(|id| list.contains(id)).count());
    });
    let elems: Vec<usize> = gone.iter().filter_map(|&id| project.entity(id).map(|e| e.elem)).collect();
    let mut doc = project.doc.clone();
    timed("cut 100 elements one by one", || {
        for &e in elems.iter().take(100).collect::<std::collections::BTreeSet<_>>().into_iter().rev() {
            doc.remove_element_inplace(e).expect("cut");
        }
    });
    let mut doc = project.doc.clone();
    let mark = doc.journal_mark();
    timed(&format!("cut {} elements in one splice", elems.len()), || doc.remove_elements_inplace(&elems).expect("cut"));
    println!("  {} splices", doc.journal_since(mark).len());
}
