//! Exploration: whether a shipped battle map's tile origins count rows as its LF image does (row 0 the image's top) or from the other
//! edge. For every placement of a sea or river tile, the LF under its origin cell both ways: sea tiles lie on the sea's LF (low), 3K's
//! river tiles on its river bed (raw 1200).
//!
//!   cargo run --release -p wce_tile --example tile_map_rows_check -- <folder with tile_map.index, tile_map.tiles, lf_height_map.dds>

use std::path::PathBuf;

use wce_tile::battle_map::tile_map::TileMap;

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("a map folder"));
    let read = |n: &str| std::fs::read(dir.join(n)).unwrap_or_else(|e| panic!("{n}: {e}"));
    let map = TileMap::parse(&read("tile_map.index"), &read("tile_map.tiles")).expect("tile map");
    let dds = read("lf_height_map.dds");
    let u32_at = |p: usize| u32::from_le_bytes([dds[p], dds[p + 1], dds[p + 2], dds[p + 3]]);
    let (lh, lw) = (u32_at(12) as usize, u32_at(16) as usize);
    let raw = |x: usize, y: usize| u16::from_le_bytes([dds[128 + (y * lw + x) * 2], dds[129 + (y * lw + x) * 2]]);
    let (w, h) = (map.width as usize, map.height as usize);
    let (px, py) = (lw / w.max(1), lh / h.max(1));
    // The LF at the middle of a cell, its row counted from the image's top (`flip` false) or bottom.
    let at = |x: usize, y: usize, flip: bool| {
        let row = if flip { h - 1 - y } else { y };
        raw(x * px + px / 2, row * py + py / 2)
    };

    println!("map {} x {} cells, version {}, LF {lw} x {lh} ({px} x {py} a cell)", w, h, map.version);
    for kind in ["sea", "river"] {
        let (mut n, mut low, mut low_f, mut bed, mut bed_f) = (0, 0, 0, 0, 0);
        for c in map.layers.iter().flatten().filter(|c| c.index > 0) {
            let name = map.names.get(c.index as usize - 1).map_or("", String::as_str).to_lowercase();
            let folder = name.replace('\\', "/");
            if !folder.split('/').any(|p| p == kind) {
                continue;
            }

            let (x, y) = (c.origin[0] as usize, c.origin[1] as usize);
            if x >= w || y >= h {
                continue;
            }

            n += 1;
            let (a, b) = (at(x, y, false), at(x, y, true));
            low += usize::from(a <= 700);
            low_f += usize::from(b <= 700);
            bed += usize::from((1195..=1205).contains(&a));
            bed_f += usize::from((1195..=1205).contains(&b));
        }

        let pc = |k: usize| if n == 0 { 0.0 } else { 100.0 * k as f64 / n as f64 };
        println!(
            "{kind}: {n} placements; LF raw <= 700 (sea): as read {:.1}%, rows flipped {:.1}%; raw 1195-1205 (3K river bed): as read {:.1}%, flipped {:.1}%",
            pc(low),
            pc(low_f),
            pc(bed),
            pc(bed_f)
        );
    }
}
