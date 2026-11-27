//! The AI hint checks a save logs (`tile_document::ai_hint_checks`, docs/re/battle_ai.md) over many tiles: per tile its problems, then a
//! count of each kind of problem and of the hints with no effect.
//!
//!   cargo run --release -p wce_tile_editor --example ai_hint_check -- <tile folder>... [--quiet]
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

/// A problem's kind: its text after the hint's name and place.
fn kind(text: &str) -> String {
    let what = text.rsplit_once(": ").map_or(text, |(_, w)| w);
    let ty = text.split_whitespace().next().unwrap_or_default();
    // The numbers in it (a midpoint, a count) differ per hint.
    let what: String = what.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    format!("{ty}: {what}")
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|a| a == "--quiet");
    let dirs: Vec<&String> = args.iter().filter(|a| *a != "--quiet").collect();
    if dirs.is_empty() {
        return Err("usage: ai_hint_check <tile folder>... [--quiet]".to_owned());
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

        let doc = TileDocument::new(project, None);
        let r = doc.ai_hint_report();
        with_problems += usize::from(!r.problems.is_empty());
        if !quiet && !r.problems.is_empty() {
            let t = doc.tile();
            println!("{name}: the tile is {:.0} x {:.0} scene units", t.extent_x() * t.unit(), t.extent_z() * t.unit());
        }

        for p in &r.problems {
            *kinds.entry(kind(&p.text)).or_default() += 1;
            if !quiet {
                println!("{name}: {}", p.text);
            }
        }

        for (k, n) in &r.no_effect {
            *no_effect.entry(k.clone()).or_default() += n;
        }
    }

    println!("\n{} tile(s), {with_problems} with problems", list.len());
    for (k, n) in &kinds {
        println!("  {n:5}  {k}");
    }

    println!("no effect:");
    for (k, n) in &no_effect {
        println!("  {n:5}  {k}");
    }

    Ok(())
}
