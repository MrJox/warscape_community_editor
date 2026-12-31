//! Three Kingdoms prefabs as TEd's prefab files (`decompile::three_kingdoms_prefab_group`): each `prefabs/<key>.bmd` of an extracted
//! folder becomes `<out>/<key>.xml` (TEd's `INSTANCE_SELECTION` with one `UserInstanceGroup`), the prefabs placed in it inlined from the
//! same folder, in the default variant; each is read back by the Prefab tool's reader (`wce_tile::prefabs::load`).
//!
//!   cargo run --release -p wce_tile_io --example tk_prefab_convert -- <extracted folder with prefabs/> <out folder> [key filter]

use std::path::Path;

use wce_tile_io::attila::decompile::three_kingdoms_prefab_group;
use wce_tile_io::attila::schema::TedSchema;
use wce_tile_io::xml::{DocStyle, write};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (root, out) = (Path::new(&a[0]), Path::new(&a[1]));
    let filter = a.get(2).map_or("", String::as_str);
    std::fs::create_dir_all(out).expect("out folder");
    let read = |p: &str| std::fs::read(root.join(p)).ok();
    let (mut ok, mut objects, mut missed, mut failed) = (0, 0, 0, vec![]);
    let mut files: Vec<_> = std::fs::read_dir(root.join("prefabs")).expect("prefabs/").flatten().map(|e| e.path()).collect();
    files.sort();
    for f in files.iter().filter(|f| f.extension().is_some_and(|x| x == "bmd")) {
        let key = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !key.contains(filter) {
            continue;
        }

        let Ok(bytes) = std::fs::read(f) else { continue };
        match three_kingdoms_prefab_group(&bytes, &key, Some(&read), None) {
            Ok((group, m)) => {
                missed += m;
                objects += group.wrapped("children").len();
                let text = write(&group, &DocStyle::ted(), &TedSchema);
                let path = out.join(format!("{key}.xml"));
                std::fs::write(&path, wce_tile::prefabs::file_text(&text)).expect("write");
                match wce_tile::prefabs::load(&path) {
                    Ok(_) => ok += 1,
                    Err(e) => failed.push(format!("{key}: read back: {e}")),
                }
            }

            Err(e) => failed.push(e),
        }
    }

    println!(
        "{ok} prefabs converted and read back ({objects} objects, {missed} nested prefab instances not inlined), {} failed",
        failed.len()
    );
    for f in failed.iter().take(10) {
        println!("FAIL {f}");
    }
}
