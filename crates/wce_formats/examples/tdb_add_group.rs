//! Adds a texture group to every climate of a `tile_database.bin` (docs/plans/tile_generator.md, P9: a mixed grass and fields group):
//! in each climate that has the group `from`, a copy of its entry (scale, outfield scale, mid-distance strength, the four variations'
//! smoothness and reflectivity) named `new`; a climate that already has `new` keeps it. The rest of the file is decoded and encoded
//! again by rpfm_lib.
//!
//!   cargo run --release -p wce_formats --example tdb_add_group -- <tile_database.bin> <out file> <new group> <from group>

use std::io::Cursor;

use rpfm_lib::files::tile_database::TileDatabase;
use rpfm_lib::files::{Decodeable, Encodeable};

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [input, output, new, from] = args.as_slice() else {
        eprintln!("usage: tdb_add_group <tile_database.bin> <out file> <new group> <from group>");
        std::process::exit(2);
    };

    let bytes = std::fs::read(input).expect("read the database");
    let mut db = TileDatabase::decode(&mut Cursor::new(&bytes), &None).expect("decode the database");
    for climate in db.climates_mut() {
        let name = climate.name().clone();
        if climate.textures().iter().any(|t| t.name() == new) {
            println!("{name}: has {new} already");
            continue;
        }

        let Some(mut copy) = climate.textures().iter().find(|t| t.name() == from).cloned() else {
            println!("{name}: no {from}, left as it is");
            continue;
        };

        copy.set_name(new.clone());
        println!("{name}: {new} added (scale {}, from {from})", copy.blend_pixel_scale());
        climate.textures_mut().push(copy);
    }

    let mut out = Vec::new();
    db.encode(&mut out, &None).expect("encode the database");
    std::fs::write(output, &out).expect("write the database");
    println!("written {output} ({} bytes)", std::fs::metadata(output).map(|m| m.len()).unwrap_or(0));
}
