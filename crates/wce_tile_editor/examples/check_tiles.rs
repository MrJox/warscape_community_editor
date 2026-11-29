//! The check pass a save runs (`tile_document::checks`) over many tiles: per tile its problems, then a count of each kind of problem
//! and of the AI hints with no effect (docs/re/battle_ai.md). The platforms are checked without the kit's building tables: the bridges
//! without a logic file are a note.
//!
//!   cargo run --release -p wce_tile_editor --example check_tiles -- <tile folder>... [--quiet]
//!
//! A tile folder is a variation's (holding tile.ted, or tile.wce) or any folder above: every one under it is taken. `--quiet` prints the
//! totals only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wce_tile::tile_project::TileProject;
use wce_tile_editor::tile_document::TileDocument;

fn tiles(dir: &Path, out: &mut Vec<PathBuf>) {
    if wce_tile::tile_project::has_tile(dir) {
        out.push(dir.to_path_buf());
        return;
    }

    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subs: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    for s in subs {
        tiles(&s, out);
    }
}

/// A problem's kind: its check and its text after the element's name and place.
fn kind(label: &str, text: &str) -> String {
    let what = text.rsplit_once(": ").map_or(text, |(_, w)| w);
    // The numbers in it (a midpoint, a count) differ per element.
    let what: String = what.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    format!("{label}: {what}")
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|a| a == "--quiet");
    let dirs: Vec<&String> = args.iter().filter(|a| *a != "--quiet").collect();
    if dirs.is_empty() {
        return Err("usage: check_tiles <tile folder>... [--quiet]".to_owned());
    }

    let mut list = vec![];
    for d in dirs {
        tiles(Path::new(d), &mut list);
    }

    let (mut kinds, mut no_effect) = (BTreeMap::<String, usize>::new(), BTreeMap::<String, usize>::new());
    let mut with_problems = 0;
    for dir in &list {
        let parts: Vec<String> = dir.components().rev().take(3).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let name = parts.into_iter().rev().collect::<Vec<_>>().join("/");
        let project = match TileProject::open(dir) {
            Ok(p) => p,
            Err(e) => {
                println!("{name}: does not open: {e}");
                continue;
            }
        };

        let mut doc = TileDocument::new(project, None);
        for (k, n) in doc.ai_hint_report().no_effect {
            *no_effect.entry(k).or_default() += n;
        }

        doc.run_checks();
        let r = doc.check_report().expect("just checked");
        with_problems += usize::from(!r.problems.is_empty());
        if !quiet && !r.problems.is_empty() {
            let t = doc.tile();
            println!("{name}: the tile is {:.0} x {:.0} scene units", t.extent_x() * t.unit(), t.extent_z() * t.unit());
        }

        for p in &r.problems {
            *kinds.entry(kind(p.kind.label(), &p.message)).or_default() += 1;
            if !quiet {
                println!("{name}: {}: {}", p.kind.label(), p.message);
            }
        }
    }

    println!("\n{} tile(s), {with_problems} with problems", list.len());
    for (k, n) in &kinds {
        println!("  {n:5}  {k}");
    }

    println!("AI hints with no effect:");
    for (k, n) in &no_effect {
        println!("  {n:5}  {k}");
    }

    Ok(())
}
