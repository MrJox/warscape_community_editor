//! A campaign map's trees against the image BOB planted them from (`wce_terrain::trees_image`): every hex of a colour the database has
//! must have one tree, of that colour's folder and within the jitter of its centre, and no other hex any.
//!
//!   cargo run --release -p wce_terrain_io --example campaign_tree_image_check -- <game dir> <campaign_maps dir> <map>...
//!
//! `<campaign_maps dir>/<map>/` has the `trees.png` and the `tree_database.xml` (a kit's `raw_data/EmpireDesignData/campaign_maps`).

use std::collections::HashMap;
use std::path::Path;

use wce_terrain::forest::Forest;
use wce_terrain::trees_image::{Hex, HexCells, JITTER, read_database};
use wce_terrain_io::attila::campaign_heights::tree_list;
use wce_vfs::{Config, GameProfile, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [game, design, maps @ ..] = &a[..] else { panic!("usage: <game dir> <campaign_maps dir> <map>...") };
    let mut config = Config::new(Path::new(game), GameProfile::from_env().clone());
    config.mod_packs = Some(vec![]);
    let vfs = Vfs::mount(&config).expect("the game's packs");
    let mut bad = 0;
    for map in maps {
        let read = |file: &str| std::fs::read(Path::new(design).join(map).join(file)).unwrap_or_else(|e| panic!("{map}/{file}: {e}"));
        let image = wce_terrain_io::attila::read_layer(&read("trees.png")).expect("trees.png");
        let kinds = read_database(&read("tree_database.xml")).expect("tree_database.xml");
        let forest = Forest::parse(&vfs.read(&tree_list(map)).expect("the tree list")).expect("the tree list");
        let hexes = HexCells::new(image.width(), image.height()).expect("a hex grid's size");

        let mut on: HashMap<Hex, Vec<(String, bool)>> = HashMap::new();
        let (mut trees, mut far, mut removable) = (0, 0, 0);
        for kind in &forest.kinds {
            let model = kind.model();
            let folder = model.rsplit_once('/').map_or("", |m| m.0);
            for t in kind.trees.iter() {
                trees += 1;
                let Some(hex) = hexes.hex_at(forest.bounds, t.at[0], t.at[2]) else {
                    far += 1;
                    continue;
                };
                let (x, z) = hexes.centre(forest.bounds, hex);
                let off = (f64::from(t.at[0]) - x).abs().max((f64::from(t.at[2]) - z).abs());
                far += usize::from(off > JITTER + 1e-3);
                on.entry(hex).or_default().push((folder.to_owned(), t.removable != 0));
            }
        }

        let (mut painted, mut others) = (0, 0);
        for hex in (0..hexes.columns).flat_map(|c| (0..hexes.rows).map(move |r| (c, r))) {
            let there = on.remove(&hex).unwrap_or_default();
            let kind = kinds.iter().find(|k| k.colour == hexes.colour(&image, hex));
            painted += usize::from(kind.is_some());
            let same = match (kind, &there[..]) {
                (None, []) => true,
                (Some(k), [(folder, r)]) => {
                    removable += usize::from(*r != k.removable);
                    k.folders.iter().any(|(f, _)| f == folder)
                }
                _ => false,
            };
            others += usize::from(!same);
        }
        println!(
            "{map}: {trees} trees, {painted} hexes painted; {others} hexes otherwise, {far} trees off their hex; {removable} cleared by farmland otherwise"
        );
        bad += others + far;
    }
    assert_eq!(bad, 0, "trees the image does not give");
}
