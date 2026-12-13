//! A binary `building_list` read as `attila::building_list`: each building's key, position, scale and turn (its heading and
//! quaternion), one a line (a test of what an export wrote: the kit walls' pieces, docs/plans/kit_walls.md phase 5; how a tile lays its
//! cliff pieces, docs/plans/tile_generator.md).
//!
//!   cargo run --release -p wce_tile_io --example building_list_dump -- <building_list> [key filter]

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::ESF;
use wce_tile_io::attila::building_list::read;

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some(list) = args.first() else {
        eprintln!("usage: building_list_dump <building_list> [key filter]");
        std::process::exit(2);
    };

    let esf = ESF::decode(&mut Cursor::new(std::fs::read(list).expect("read")), &None).expect("ESF");
    let filter = args.get(1).cloned().unwrap_or_default();
    for b in read(&esf).expect("building list").iter().filter(|b| b.key.contains(&filter)) {
        // The heading: where the building's local +z points, in degrees about y (0: +z, 90: +x), from its quaternion.
        let [x, y, z, w] = b.orientation;
        let (fx, fz) = (2.0 * (x * z + w * y), 1.0 - 2.0 * (x * x + y * y));
        let yaw = fx.atan2(fz).to_degrees();
        println!(
            "{} at ({:.2}, {:.2}, {:.2}) scale {:?} yaw {yaw:.1} quat [{x:.3}, {y:.3}, {z:.3}, {w:.3}]",
            b.key, b.position[0], b.position[1], b.position[2], b.scale
        );
    }
}
