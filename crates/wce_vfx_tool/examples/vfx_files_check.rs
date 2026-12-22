//! Every effect of a game (`vfx/**/*.xml` in its packs) through what the VFX tool does to it: opened and saved unedited, every curve text
//! read, written and edited, and a new effect compared with the game's own files.
//!
//!   cargo run --release -p wce_vfx_tool --example vfx_files_check
//!
//! The game is the settings' (or `WCE_GAME_KEY` and `WCE_GAME`). Per curve text: written back unchanged, as many curves as it has heads
//! before the list of axes, the same keys as the particle system reads; each key moved up, then onto the next one's time, with the
//! expected text put together by hand (its two numbers replaced, everything else kept; at one time the two may change places); a key added
//! (as many fields as its neighbours') and taken out again; an interpolation set and set back. Exits 1 on any fault.

use std::collections::{BTreeMap, BTreeSet};

use wce_assets::vfx_def::parse_curves;
use wce_formats::xml_doc::{XmlDoc, decode_entities};
use wce_foundation::settings::Settings;
use wce_vfs::{Config, GameProfile, Vfs};
use wce_vfx_tool::curves::{Curves, INTERPOLATIONS, format_number};
use wce_vfx_tool::model::VfxIndex;
use wce_vfx_tool::new::reference_text;

#[derive(Default)]
struct Totals {
    texts: usize,
    axes: usize,
    curves: usize,
    keys: usize,
    fields: BTreeMap<usize, usize>,
    unordered: usize,

    /// Keys moved onto the next one's time that then changed places with it.
    swapped: usize,
    faults: Vec<String>,
}

/// The text as its curves' pieces between `;` and what follows them from `:` on, without the tool's reader.
fn pieces(text: &str) -> (Vec<Vec<String>>, &str) {
    let end = text.find(':').unwrap_or(text.len());
    let curves = text[..end].trim_end_matches('|').split('|').map(|c| c.split(';').map(str::to_owned).collect()).collect();
    (curves, &text[end..])
}

fn join(curves: &[Vec<String>], rest: &str) -> String {
    curves.iter().map(|c| c.join(";")).collect::<Vec<_>>().join("|") + rest
}

fn number(text: &str) -> f32 {
    text.trim().parse().unwrap_or(f32::NAN)
}

/// The edits of one curve text; a fault's description.
fn check_text(text: &str, totals: &mut Totals) -> Result<(), String> {
    let curves = Curves::parse(text);
    if curves.write() != text {
        return Err("written back differently".to_owned());
    }

    let (by_hand, rest) = pieces(text);
    let names = by_hand.iter().map(|c| c[0].split(',').next().unwrap_or_default()).collect::<Vec<_>>();
    if curves.curves.iter().map(|c| c.name()).collect::<Vec<_>>() != names {
        return Err(format!("the curves are not {names:?}"));
    }

    let read = parse_curves(text);
    if read.len() != names.iter().collect::<BTreeSet<_>>().len()
        || curves.curves.iter().any(|c| read.get(c.name()).is_none_or(|r| r.keys != c.points()))
    {
        return Err("the particle system reads other curves".to_owned());
    }

    totals.texts += 1;
    totals.axes += usize::from(!rest.is_empty());
    for (i, hand) in by_hand.iter().enumerate() {
        let points = curves.curves[i].points();
        let keys = hand[1..].iter().filter(|k| !k.is_empty()).map(|k| k.split(',').collect::<Vec<_>>()).collect::<Vec<_>>();
        if keys.len() != points.len() {
            return Err(format!("{}: {} keys read of {}", names[i], points.len(), keys.len()));
        }

        // The keys' places in t order.
        let mut order = (0..keys.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| number(keys[a][0]).total_cmp(&number(keys[b][0])));
        let unordered = !order.is_sorted();
        totals.curves += 1;
        totals.keys += keys.len();
        totals.unordered += usize::from(unordered);

        for (place, &k) in order.iter().enumerate() {
            *totals.fields.entry(keys[k].len()).or_default() += 1;
            if let Some((a, b)) = curves.curves[i].sorted_keys()[place].interpolations()
                && let Some(word) = [a, b].into_iter().find(|w| !INTERPOLATIONS.iter().any(|(known, _)| known == w))
            {
                return Err(format!("{}: an unknown interpolation '{word}'", names[i]));
            }

            // Moved up, and onto the time of the key after it (unless others are there too).
            let (t, v) = points[place];
            let next = order.get(place + 1).copied().filter(|_| points.iter().filter(|p| p.0 == points[place + 1].0).count() == 1);
            for point in [Some((t, v + 1.5)), next.map(|_| (points[place + 1].0, v))].into_iter().flatten() {
                let mut to = points.clone();
                to[place] = point;
                let mut edited = curves.clone();
                edited.curves[i].set_points(&to);

                let mut expected = by_hand.clone();
                let mut fields = keys[k].iter().map(|f| (*f).to_owned()).collect::<Vec<_>>();
                fields[0] = format_number(point.0);
                fields[1] = format_number(point.1);
                expected[i][k + 1] = fields.join(",");

                // Without a list of axes (Attila) an edited curve's keys are written in t order; with one only two keys at one time change
                // places, when the later one comes first in the file.
                if unordered && rest.is_empty() {
                    let sorted = order.iter().map(|&k| expected[i][k + 1].clone()).collect::<Vec<_>>();
                    expected[i].splice(1..=sorted.len(), sorted);
                } else if let Some(next) = next
                    && point.0 != t
                    && next < k
                {
                    expected[i].swap(k + 1, next + 1);
                    totals.swapped += 1;
                }

                let (got, expected) = (edited.write(), join(&expected, rest));
                if got.trim_end_matches('|') != expected {
                    return Err(format!("{}, key {place} moved: {got}\n    not {expected}", names[i]));
                }
            }
        }

        // A key added after the first, then taken out again.
        let Some(&(t, v)) = points.first() else { continue };
        let mut to = points.clone();
        to.insert(1, (points.get(1).map_or(t + 0.25, |n| (t + n.0) * 0.5), v + 1.0));
        let mut edited = curves.clone();
        edited.curves[i].set_points(&to);
        let written = edited.write();
        let (after, after_rest) = pieces(&written);
        let count = |c: &[Vec<String>]| c.iter().map(|c| c[1..].iter().filter(|k| !k.is_empty()).count()).sum::<usize>();
        let fields = |c: &Vec<String>| c[1..].iter().filter(|k| !k.is_empty()).map(|k| k.split(',').count()).collect::<BTreeSet<_>>();
        if count(&after) != count(&by_hand) + 1 || fields(&after[i]) != fields(hand) || after_rest != rest {
            return Err(format!("{}, a key added: {written}", names[i]));
        }

        edited.curves[i].set_points(&points);
        if edited.write() != text && !(unordered && rest.is_empty()) {
            return Err(format!("{}, the key added taken out again: {}", names[i], edited.write()));
        }

        // An interpolation set, and set back.
        let first = curves.curves[i].sorted_keys()[0].interpolations().map(|(_, leaves)| leaves.to_owned());
        if let Some(word) = first {
            let mut edited = curves.clone();
            edited.curves[i].set_interpolation(0, 1, "bezier_q");
            let changed = edited.write() != text;
            edited.curves[i].set_interpolation(0, 1, &word);
            if !changed || edited.write() != text {
                return Err(format!("{}, an interpolation set and set back: {}", names[i], edited.write()));
            }
        }
    }

    Ok(())
}

/// The attribute names of each kind of element (its path of names), in order.
fn attributes(doc: &XmlDoc, out: &mut BTreeMap<String, BTreeSet<Vec<String>>>) {
    fn walk(doc: &XmlDoc, e: usize, parent: &str, out: &mut BTreeMap<String, BTreeSet<Vec<String>>>) {
        let el = &doc.elements()[e];
        let path = format!("{parent}/{}", el.name);
        out.entry(path.clone()).or_default().insert(el.attrs.iter().map(|a| a.name.clone()).collect());
        for &c in &el.children {
            walk(doc, c, &path, out);
        }
    }

    for &r in doc.roots() {
        walk(doc, r, "", out);
    }
}

fn run() -> Result<bool, String> {
    let profile = GameProfile::from_env();
    let game = Settings::load_default().game_dir().ok_or("the game folder is not set (in the settings or WCE_GAME)")?;
    let vfs = Vfs::mount(&Config::new(game, profile.clone())).map_err(|e| e.to_string())?;
    let files = vfs.list("vfx/", ".xml").into_iter().filter(|p| vfs.owners(p).iter().any(|&o| !vfs.packs()[o].is_mod)).collect::<Vec<_>>();

    let mut totals = Totals::default();
    let (mut same, mut emitters, mut refs) = (0, 0, 0);
    let mut known = BTreeMap::new();
    for path in &files {
        let bytes = vfs.read(path).map_err(|e| format!("{path}: {e}"))?;
        let doc = match XmlDoc::parse(bytes.clone()) {
            Ok(doc) => doc,

            // One of Attila's files is no whole UTF-16 text (docs/formats/weather_files.md, "VFX"): the tool refuses to open it.
            Err(e) if bytes.len() % 2 == 1 => {
                println!("not opened: {path}: {e}");
                continue;
            }

            Err(e) => {
                totals.faults.push(format!("{path}: {e}"));
                continue;
            }
        };

        if doc.save() == bytes {
            same += 1;
        } else {
            totals.faults.push(format!("{path}: saved differently"));
        }

        attributes(&doc, &mut known);
        let ix = VfxIndex::new(&doc);
        emitters += ix.emitters.len();
        refs += ix.refs.len();
        let props = ix.emitters.iter().flat_map(|e| &e.props).chain(ix.chains.iter().flat_map(|c| &c.modifiers).flat_map(|m| &m.props));
        for p in props {
            let raw = doc.inner_text(p.elem).unwrap_or_default();
            let text = String::from_utf8_lossy(&decode_entities(&raw)).into_owned();
            if text.trim().is_empty() {
                continue;
            }

            if let Err(m) = check_text(&text, &mut totals) {
                totals.faults.push(format!("{path}, {}: {m}", p.name));
            }
        }
    }

    // A new effect has no element or list of attributes the game's own have not.
    let new = XmlDoc::parse(reference_text(profile, "library", &["emitter".to_owned()]).into_bytes()).map_err(|e| e.to_string())?;
    let mut ours = BTreeMap::new();
    attributes(&new, &mut ours);
    for (path, lists) in &ours {
        for list in lists.iter().filter(|l| !known.get(path).is_some_and(|k| k.contains(*l))) {
            totals.faults.push(format!("a new effect's {path} has {list:?}, no file of the game does"));
        }
    }

    println!("{}: {} effects, {same} saved back byte for byte; {emitters} emitters, {refs} references", profile.display_name, files.len());
    println!(
        "{} curve texts ({} with a list of axes), {} curves, {} keys (by their fields: {:?}), {} curves out of t order",
        totals.texts, totals.axes, totals.curves, totals.keys, totals.fields, totals.unordered
    );
    println!("each key moved, and onto the next one's time: {} changed places in the file", totals.swapped);
    println!("{} faults", totals.faults.len());
    for f in totals.faults.iter().take(10) {
        println!("FAIL {f}");
    }

    Ok(totals.faults.is_empty() && !files.is_empty())
}

fn main() {
    match run() {
        Ok(true) => println!("OK"),
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
