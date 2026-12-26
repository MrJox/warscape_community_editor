//! The `.twui.xml` gate, on every text layout of the game's packs (Three Kingdoms, Warhammer III): each one saves unedited byte for
//! byte, and each tree edit (add a child, duplicate, move, rename, delete) leaves a layout that reads again, with no structural problem
//! it did not have, the components where they were put, and an undoing edit giving the file back (delete of an added child, a rename and
//! a move out and back). Where nodes share a GUID, every component above them is deleted too. In the packs, each component's elements must
//! have the name `element_name` makes of its id.
//!
//!   WCE_GAME_KEY=three_kingdoms cargo run --release -p wce_ui_model --example twui_check -- --game <game folder> [--list]
//!   cargo run --release -p wce_ui_model --example twui_check -- <file.twui.xml> ... [--list]      (files on disk, a mod's say)

use wce_formats::xml_doc::XmlDoc;
use wce_ui_model::twui::{self, TwuiIndex};

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn check(path: &str, bytes: &[u8], rng: &mut Rng) -> Result<usize, String> {
    let d = XmlDoc::parse(bytes.to_vec()).map_err(|e| format!("parse: {e}"))?;
    if d.save() != bytes {
        return Err("unedited save differs".to_owned());
    }

    let before = twui::problems(&d).len();
    let worse = |d: &XmlDoc, what: &str| -> Result<(), String> {
        let again = XmlDoc::parse(d.save()).map_err(|e| format!("{what}: does not read again: {e}"))?;
        let p = twui::problems(&again);
        if p.len() > before { Err(format!("{what}: {}", p[before.min(p.len() - 1)])) } else { Ok(()) }
    };

    let ix = TwuiIndex::of(&d);
    let root = ix.root(&d).and_then(|r| d.get(r, "this")).ok_or("no hierarchy root")?;
    let mut nodes: Vec<String> = ix.nodes.keys().filter(|g| **g != root && !ix.shared.contains(*g)).cloned().collect();
    nodes.sort();
    let mut edits = 0;

    // Delete each component above nodes that share a GUID.
    for n in &nodes {
        if twui::subtree_guids(&d, n).iter().any(|g| ix.shared.contains(g)) {
            worse(&twui::delete(&d, n).map_err(|e| format!("delete {n}: {e}"))?, "delete above a shared GUID")?;
            edits += 1;
        }
    }

    // Add a child to a random node, then delete it: the file again.
    let parent = if nodes.is_empty() { root.clone() } else { nodes[rng.next(nodes.len())].clone() };
    let (added, g) = twui::add_child(&d, &parent, "wce_check").map_err(|e| format!("add: {e}"))?;
    worse(&added, "add")?;
    let gone = twui::delete(&added, &g).map_err(|e| format!("delete the added: {e}"))?;
    if gone.save() != bytes {
        return Err(format!("add then delete under {parent} is not the file"));
    }

    edits += 2;
    if nodes.is_empty() {
        return Ok(edits);
    }

    // Duplicate, rename (there and back) and delete a random node.
    let n = nodes[rng.next(nodes.len())].clone();
    if !twui::subtree_guids(&d, &n).iter().any(|g| ix.shared.contains(g)) {
        let (dup, copy) = twui::duplicate(&d, &n).map_err(|e| format!("duplicate {n}: {e}"))?;
        worse(&dup, "duplicate")?;
        if twui::subtree_guids(&dup, &copy).len() != twui::subtree_guids(&d, &n).len() {
            return Err(format!("duplicate of {n} has another shape"));
        }

        edits += 1;
    }

    let renamed = twui::rename(&d, &n, "wce_renamed").map_err(|e| format!("rename {n}: {e}"))?;
    worse(&renamed, "rename")?;
    let id = d.get(ix.comps[&n], "id").unwrap_or_default();
    if twui::element_name(&id) == d.elements()[ix.comps[&n]].name {
        let back = twui::rename(&renamed, &n, &id).map_err(|e| format!("rename {n} back: {e}"))?;
        if back.save() != bytes {
            return Err(format!("{n} renamed and back to '{id}' is not the file"));
        }

        edits += 1;
    }

    worse(&twui::delete(&d, &n).map_err(|e| format!("delete {n}: {e}"))?, "delete")?;
    edits += 2;

    // Move a random node under another (not its own subtree) and back to its place: the file again.
    let own = twui::subtree_guids(&d, &n);
    let targets: Vec<&String> = nodes.iter().chain(std::iter::once(&root)).filter(|g| !own.contains(g)).collect();
    if !targets.is_empty() {
        let to = targets[rng.next(targets.len())].clone();
        let moved = twui::move_node(&d, &n, &to, None).map_err(|e| format!("move {n} under {to}: {e}"))?;
        worse(&moved, "move")?;
        let mix = TwuiIndex::of(&moved);
        if d.elements()[mix.nodes[&n]].parent.is_some()
            && moved.get(moved.elements()[mix.nodes[&n]].parent.unwrap_or_default(), "this").as_deref() != Some(&to)
        {
            return Err(format!("{n} is not under {to} after the move"));
        }

        // Back: before its old next sibling, or last under its old parent.
        let el = &d.elements()[ix.nodes[&n]];
        let old_parent = d.get(el.parent.ok_or("no parent")?, "this").ok_or("parent without GUID")?;
        let siblings = &d.elements()[el.parent.unwrap_or_default()].children;
        let at = siblings.iter().position(|&s| s == ix.nodes[&n]).unwrap_or_default();
        let next = siblings.get(at + 1).and_then(|&s| d.get(s, "this"));
        let back = twui::move_node(&moved, &n, &old_parent, next.as_deref()).map_err(|e| format!("move {n} back: {e}"))?;
        if back.save() != bytes {
            return Err(format!("{n} moved under {to} and back is not the file ({path})"));
        }

        edits += 2;
    }

    Ok(edits)
}

/// The one component of Three Kingdoms' whose elements have another name than its id makes (`gain_per_turn_effect_entry`).
const NAMED_OTHERWISE: &str = "gain__per_turn_effect_entry";

/// The components whose elements are not named as [`twui::element_name`] names their id, of how many.
fn misnamed(d: &XmlDoc) -> (Vec<String>, usize) {
    let ix = TwuiIndex::of(d);
    let comps = ix.components.map(|c| d.elements()[c].children.clone()).unwrap_or_default();
    let wrong = |&&c: &&usize| d.get(c, "id").is_some_and(|id| id != NAMED_OTHERWISE && twui::element_name(&id) != d.elements()[c].name);
    let list =
        comps.iter().filter(wrong).map(|&c| format!("<{}> for the id '{}'", d.elements()[c].name, d.get(c, "id").unwrap_or_default()));
    (list.collect(), comps.len())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut game, mut list, mut files) = (None, false, vec![]);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--game" => game = args.next(),
            "--list" => list = true,
            _ => files.push(a),
        }
    }

    // Files on disk, else the game's packs.
    let vfs = files.is_empty().then(|| {
        let game = game.or_else(|| std::env::var("WCE_GAME").ok()).expect("--game <folder>, WCE_GAME or files");
        wce_vfs::Vfs::mount(&wce_vfs::Config::new(game, wce_vfs::GameProfile::from_env().clone())).expect("mount")
    });
    let mut paths: Vec<String> = match &vfs {
        Some(vfs) => vfs.files().keys().filter(|p| p.starts_with("ui/") && p.ends_with(".twui.xml")).cloned().collect(),
        None => files,
    };
    paths.sort();
    let read = |p: &str| -> Result<Vec<u8>, String> {
        match &vfs {
            Some(vfs) => vfs.read(p).map_err(|e| e.to_string()),
            None => std::fs::read(p).map_err(|e| e.to_string()),
        }
    };
    let mut rng = Rng(0x7775_6963);
    let (mut ok, mut edits, mut failed, mut with_problems, mut named) = (0, 0, vec![], 0, 0);
    let start = std::time::Instant::now();
    for p in &paths {
        let Ok(bytes) = read(p) else {
            failed.push(format!("{p}: unreadable"));
            continue;
        };

        if let Ok(d) = XmlDoc::parse(bytes.clone()) {
            let problems = twui::problems(&d);
            with_problems += usize::from(!problems.is_empty());
            if list && !problems.is_empty() {
                println!("problems {p}: {problems:?}");
            }

            let (wrong, of) = misnamed(&d);
            named += of - wrong.len();
            for w in wrong {
                // A mod's file may be named by hand: only said.
                if vfs.is_some() {
                    failed.push(format!("{p}: {w}"));
                } else {
                    println!("name {p}: {w}");
                }
            }
        }

        match check(p, &bytes, &mut rng) {
            Ok(n) => {
                ok += 1;
                edits += n;
            }

            Err(e) => failed.push(format!("{p}: {e}")),
        }
    }

    for f in &failed {
        println!("FAIL {f}");
    }

    println!(
        "{ok}/{} layouts pass ({edits} edits checked, {with_problems} with structural problems of their own, {named} components named by \
         their id) in {:.1} s",
        paths.len(),
        start.elapsed().as_secs_f32()
    );
    if !failed.is_empty() {
        std::process::exit(1);
    }
}
