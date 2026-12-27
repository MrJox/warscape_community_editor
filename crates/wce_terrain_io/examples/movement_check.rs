//! A shipped campaign map's own tiles against its own movement map (`attila::movement`): the areas that disagree are few and small, and a
//! block of sea painted inland, of ground at sea and of road far from one are each found; no road lacks its tiles until they are gone.
//!
//!   cargo run -p wce_terrain_io --example movement_check -- <game folder> <map, e.g. main_attila_map> [areas allowed, 0] [bare roads allowed, 0]
//!
//! `WCE_MODS` (packs, comma separated) mounts mods. Exit 1 when one fails.

use std::path::Path;
use std::sync::Arc;

use wce_foundation::game::GameProfile;
use wce_terrain_io::attila::movement::{Kind, Movement};
use wce_terrain_io::attila::start::CampaignSource;
use wce_tile::battle_map::tile_list::TileList;
use wce_vfs::{Config, Vfs};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game_dir, map) = (Path::new(&a[0]), a[1].as_str());
    let allowed = |i: usize| a.get(i).and_then(|n| n.parse().ok()).unwrap_or(0usize);
    let game = GameProfile::from_env().clone();
    let mut cfg = Config::new(game_dir, game.clone());
    cfg.mod_packs = Some(std::env::var("WCE_MODS").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default());
    let vfs = Arc::new(Vfs::mount(&cfg).expect("vfs"));
    let list = TileList::parse(&vfs.read(&format!("terrain/campaigns/{map}/terrain.tile_list")).expect("the tile list")).expect("a list");
    let source = CampaignSource::open(vfs, &game, Some(game_dir.to_path_buf())).expect("the campaign's files");
    let movement = Movement::read(&source, map).expect("the movement map");

    // The tiles' cells, square by their location's `<n>x<n>` (the ordinary sets'; the others' origin alone).
    let [w, h] = list.battle_size;
    let mut kinds = vec![Kind::Either; w as usize * h as usize];
    for p in list.placements.iter().filter(|p| !matches!(p.flags & 0x700, 0x100 | 0x300)) {
        let mut parts = list.names[p.name].split('\\').skip(3);
        let kind = Kind::of_set(parts.next().unwrap_or_default());
        let size: i32 = parts.next().and_then(|s| s.split_once('x')).and_then(|(n, m)| (n == m).then(|| n.parse().ok())?).unwrap_or(1);
        for (x, y) in (0..size).flat_map(|dy| (0..size).map(move |dx| (i32::from(p.x) + dx, i32::from(p.y) + dy))) {
            if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                kinds[y as usize * w as usize + x as usize] = kind;
            }
        }
    }

    let mut failed = 0;
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        failed += usize::from(!ok);
    };
    let t = std::time::Instant::now();
    let own = movement.disagreements(w, h, &kinds);
    check(
        own.len() <= allowed(2),
        format!("{map}: {} areas as shipped, in {:.1?}: {:?}", own.len(), t.elapsed(), &own[..own.len().min(12)]),
    );

    let bare = movement.bare_roads(w, h, &kinds);
    let hexes: usize = bare.iter().map(|b| b.0).sum();
    check(bare.len() <= allowed(3), format!("{} roads without a tile near, {hexes} hexes: {:?}", bare.len(), &bare[..bare.len().min(8)]));
    let without: Vec<Kind> = kinds.iter().map(|&k| if k == Kind::Road { Kind::Ground } else { k }).collect();
    let bare = movement.bare_roads(w, h, &without);
    check(!bare.is_empty(), format!("without its road tiles: {} roads, the longest {:?}", bare.len(), bare.first()));

    // The middle of the largest square of one kind, painted with another.
    for (under, paint) in [(Kind::Ground, Kind::Sea), (Kind::Sea, Kind::Ground), (Kind::Ground, Kind::Road)] {
        let mut side = vec![0u32; kinds.len()];
        let mut best = (0, 0);
        for c in 0..kinds.len() {
            if kinds[c] == under {
                let (x, y) = (c as u32 % w, c as u32 / w);
                let up = |dx: u32, dy: u32| if x >= dx && y >= dy { side[((y - dy) * w + x - dx) as usize] } else { 0 };
                side[c] = 1 + up(1, 0).min(up(0, 1)).min(up(1, 1));
                best = best.max((side[c], c));
            }
        }

        let (cx, cy) = (best.1 as u32 % w - best.0 / 2, best.1 as u32 / w - best.0 / 2);
        let mut painted = kinds.clone();
        for (x, y) in (cy - 2..=cy + 2).flat_map(|y| (cx - 2..=cx + 2).map(move |x| (x, y))) {
            painted[(y * w + x) as usize] = paint;
        }

        let found = movement.disagreements(w, h, &painted);
        let new = found.iter().find(|d| !own.contains(d));
        check(
            new.is_some_and(|d| d.kind == paint && d.cells >= 20) && found.len() == own.len() + 1,
            format!("{paint:?} over {under:?} at {cx}, {cy} ({} cells across): {new:?}", best.0),
        );
    }

    std::process::exit(i32::from(failed > 0));
}
