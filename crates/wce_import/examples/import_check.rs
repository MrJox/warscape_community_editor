//! Imports a kit's own sources into a throw-away project, imports them again, and deletes them, as a script would.
//!
//!   cargo run --release -p wce_import --example import_check -- <raw_data folder>... [--into <folder BOB wrote>]... [--kinds <raw_data>]... [--ready <working_data>]...
//!
//! Checks that every texture is imported or refused with a reason; that it goes where BOB put it (a file of its name in a `--into` folder,
//! a `working_data`); that a second import and a reimport change nothing; that a reimport brings a deleted file back; and that deleting
//! everything leaves an empty project. `--kinds` tells what every `.cs2` of a kit is, from its contents and with its folder's help.
//! `--ready` checks a folder's game files, which are all good, as an import does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use wce_formats::cas2::Cas2File;
use wce_import::{Choices, Kind, Level, Problem, Project, delete, import, list, look, names, ready, reimport, scene};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() { files(&e.path(), out) } else { out.push(e.path()) }
    }
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (u64, String)> {
    let mut all = vec![];
    files(dir, &mut all);
    let read = |p: PathBuf| {
        let bytes = std::fs::read(&p).expect("read");
        (p, (bytes.len() as u64, wce_import::hash(&bytes)))
    };
    all.into_iter().map(read).collect()
}

/// What the kit's scenes are taken for; the number of those whose contents say something else than their folder.
fn kinds(raw: &Path) -> usize {
    let mut found = vec![];
    files(raw, &mut found);
    found.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cs2")));
    let mut table: BTreeMap<(String, String), usize> = BTreeMap::new();
    let (mut wrong, mut problems) = (0, BTreeMap::<String, usize>::new());
    for p in &found {
        let Ok(scene) = Cas2File::parse(&std::fs::read(p).expect("read")) else {
            println!("can't be read: {}", p.display());
            wrong += 1;
            continue;
        };
        let inner = p.strip_prefix(raw).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let folder: Vec<&str> = inner.split('/').take(4).collect();
        let (folder, _) = folder.split_at(folder.len().min(3));
        let (alone, kind) = (scene::kind_of_contents(&scene), scene::kind(&scene, p));
        let id = |k: Option<Kind>| k.map_or("?", Kind::id);
        *table.entry((folder.join("/"), format!("{} (contents alone: {})", id(kind), id(alone)))).or_default() += 1;
        // A file of cameras only is part of nothing that is imported.
        wrong += usize::from(kind.is_none() && scene.cameras.is_empty());
        for problem in scene::check(&scene) {
            let text = problem.text.split('`').step_by(2).collect::<Vec<_>>().join("..");
            let n = problems.entry(text.chars().filter(|c| !c.is_ascii_digit()).collect()).or_default();
            if *n == 0 {
                println!("{inner}: {problem}");
            }

            *n += 1;
        }
    }

    table.iter().for_each(|((folder, kind), n)| println!("{n:5}  {folder:46} {kind}"));
    problems.iter().for_each(|(text, n)| println!("{n:5} x {text}"));

    // The kits' own files are good.
    wrong + problems.len()
}

/// Checks a folder's game files; the number of those an import would refuse.
fn ready_files(dir: &Path) -> usize {
    let mut found = vec![];
    files(dir, &mut found);
    let (mut refused, mut n, mut warned) = (0, BTreeMap::<String, usize>::new(), 0);
    for p in &found {
        let (_, ending) = names::split(&p.to_string_lossy());
        if !ready::ENDINGS.contains(&ending.as_str()) {
            continue;
        }

        let problems = ready::check(&ending, &std::fs::read(p).expect("read"));
        for problem in problems.iter().filter(|p| p.blocks()) {
            println!("{}: {problem}", p.display());
        }

        refused += usize::from(problems.iter().any(Problem::blocks));
        warned += usize::from(!problems.is_empty());
        *n.entry(ending).or_default() += 1;
    }

    println!("{}: {n:?}, {warned} with something to say, {refused} refused", dir.display());
    refused
}

fn main() {
    let (mut raws, mut intos, mut scenes, mut readies) = (vec![], vec![], vec![], vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--into" => intos.push(PathBuf::from(args.next().expect("a folder"))),
            "--kinds" => scenes.push(PathBuf::from(args.next().expect("a folder"))),
            "--ready" => readies.push(PathBuf::from(args.next().expect("a folder"))),
            _ => raws.push(PathBuf::from(a)),
        }
    }

    let mut bad = scenes.iter().map(|s| kinds(s)).sum::<usize>();
    bad += readies.iter().map(|s| ready_files(s)).sum::<usize>();
    let root = std::env::temp_dir().join(format!("wce_import_check_{}", std::process::id()));
    let project = Project::new(root.join("project"), &root);
    let mut say = |what: &str, count: usize| {
        println!("{} {what}: {count}", if count == 0 { "ok   " } else { "WRONG" });
        bad += count;
    };

    if !raws.is_empty() {
        let mut tga = vec![];
        raws.iter().for_each(|r| files(r, &mut tga));
        tga.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")));
        let mut bobs = vec![];
        intos.iter().for_each(|d| files(d, &mut bobs));
        let below = |p: &PathBuf| {
            let p = p.to_string_lossy().replace('\\', "/").to_lowercase();
            p.rsplit_once("/working_data/").map(|(_, inner)| inner.to_owned())
        };
        let bobs: BTreeSet<String> = bobs.iter().filter_map(below).collect();
        let bob_names: BTreeSet<&str> = bobs.iter().filter_map(|b| b.rsplit('/').next()).collect();

        let start = Instant::now();
        let (out, refused) = import(&project, look(&project, &tga, &Choices::default()), &|_| None, |_, _, _| true);
        let done: Vec<_> = out.iter().filter(|o| o.imported()).collect();
        println!("{} files, {} textures imported in {:.1} s", tga.len(), done.len(), start.elapsed().as_secs_f32());
        let mut said: BTreeMap<(Level, String), Vec<&str>> = BTreeMap::new();
        for (o, p) in out.iter().flat_map(|o| o.problems.iter().map(move |p| (o, p))) {
            said.entry((p.level, p.text.clone())).or_default().push(&o.asset);
        }

        said.iter().rev().for_each(|((level, text), assets)| println!("  {level:?} x {}: {text} ({})", assets.len(), assets[0]));
        say("refused", refused.len());
        say("not imported without a reason", out.iter().filter(|o| !o.imported() && o.problems.is_empty()).count());

        let (mut same, mut elsewhere) = (0, 0);
        for w in done.iter().flat_map(|o| &o.written) {
            if bobs.contains(w) {
                same += 1;
            } else if bob_names.contains(w.rsplit('/').next().unwrap_or(w)) {
                println!("  not where BOB put it: {w}");
                elsewhere += 1;
            }
        }

        println!("{same} are where BOB put them");
        say("elsewhere", elsewhere);

        let before = snapshot(&root);
        say("stale after the import", list(&project).values().filter(|(_, s)| !s.up_to_date()).count());
        let again: Vec<PathBuf> = list(&project).into_values().map(|(p, _)| p).collect();
        let mut failed = 0;
        for settings in &again {
            let (out, _) = import(&project, reimport(&project, settings, &Choices::default()), &|_| None, |_, _, _| true);
            failed += usize::from(out.len() != 1 || !out[0].imported());
        }

        say("reimports that failed", failed);
        say("files a reimport changed", usize::from(snapshot(&root) != before));

        if let Some(one) = done.first() {
            std::fs::remove_file(project.loose_dir().join(&one.written[0])).expect("delete");
            let stale: Vec<PathBuf> = list(&project).into_values().filter(|(_, s)| s.stale()).map(|(p, _)| p).collect();
            say("wrong number of stale imports after one file went", stale.len().abs_diff(1));
            stale.iter().for_each(|s| drop(import(&project, reimport(&project, s, &Choices::default()), &|_| None, |_, _, _| true)));
            say("files not brought back", usize::from(snapshot(&root) != before));
        }

        say("deletes that failed", again.iter().filter(|s| !delete(&project, s, false).problems.is_empty()).count());
        let mut left = vec![];
        files(&root.join("project"), &mut left);
        say("files left after deleting all", left.len());
    }

    let _ = std::fs::remove_dir_all(&root);
    println!("{}", if bad == 0 { "all as it should be" } else { "SOMETHING IS WRONG" });
    std::process::exit(i32::from(bad > 0));
}
