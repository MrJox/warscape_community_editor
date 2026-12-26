//! Lays out every `.twui.xml` layout of the game's packs as the canvas does: as written, and with a schema for the default player with the
//! game's tables, texts and scripts. Fails when a template or an embedded layout is in no pack, a layout draws nothing but its root while
//! its tree has more to show, or something is placed at no finite position. Prints what was drawn and which layouts took longest.
//!
//!   WCE_GAME_KEY=three_kingdoms cargo run --release -p wce_ui_model --example twui_layout_check -- --game <game folder>
//!       [--schema <rpfm's schema of the game>] [--list]

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Instant;

use wce_formats::xml_doc::XmlDoc;
use wce_ui_model::draw::DrawKind;
use wce_ui_model::twui_layout::{LayoutInputs, UiContext, layout_with, parse_font_categories, script_ids};
use wce_ui_model::ui_db::UiDb;
use wce_ui_model::{loc, lua, twui};
use wce_vfs::Vfs;

#[derive(Default)]
struct Drawn {
    components: usize,
    pictures: usize,
    texts: usize,
    seconds: f32,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut game, mut schema, mut list) = (None, None, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--game" => game = args.next(),
            "--schema" => schema = args.next(),
            "--list" => list = true,
            _ => {}
        }
    }

    let game = game.or_else(|| std::env::var("WCE_GAME").ok()).expect("--game <folder> or WCE_GAME");
    let vfs = Vfs::mount(&wce_vfs::Config::new(game, wce_vfs::GameProfile::from_env().clone())).expect("mount");
    let cats = vfs.read("ui/fontcategories.xml").map(|b| parse_font_categories(&b)).unwrap_or_default();
    let texts = loc::load_loc(&vfs);
    let db = schema.map(|s| Rc::new(UiDb::load(&vfs, std::path::Path::new(&s), &texts)));
    if let Some(db) = &db {
        assert!(!db.factions.is_empty() && !db.campaigns.is_empty() && !db.posts.is_empty(), "the schema does not read the game's tables");
    }

    let scripts: Vec<String> = vfs
        .list("script/", ".lua")
        .into_iter()
        .filter_map(|p| vfs.read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|t| t.contains(lua::PUBLISH))
        .collect();

    // The layouts others use, by path.
    let used: RefCell<HashMap<String, Option<Rc<XmlDoc>>>> = RefCell::default();
    let load = |path: &str| -> Option<Rc<XmlDoc>> {
        let read = || vfs.read(&path.to_lowercase()).ok().and_then(|b| XmlDoc::parse(b).ok()).map(Rc::new);
        used.borrow_mut().entry(path.to_owned()).or_insert_with(read).clone()
    };

    let mut failed: Vec<String> = vec![];
    let mut total = [Drawn::default(), Drawn::default()];
    let mut slowest: Vec<(f32, String)> = vec![];
    let (mut layouts, mut deepest) = (0, 0);
    for path in vfs.list("ui/", ".twui.xml") {
        let Some(d) = vfs.read(path).ok().and_then(|b| XmlDoc::parse(b).ok()) else {
            failed.push(format!("{path}: unreadable"));
            continue;
        };
        layouts += 1;
        if let Err(e) = twui::check_depth(&d) {
            failed.push(format!("{path}: {e}"));
        }

        fn depth(n: &twui::TreeNode) -> usize {
            n.children.iter().map(depth).max().unwrap_or(n.depth)
        }

        let tree = twui::tree(&d);
        deepest = deepest.max(tree.as_ref().map_or(0, depth));

        let ids = script_ids(&d);
        let context = db.as_ref().map(|db| {
            let packs: HashMap<_, _> =
                ids.iter().filter_map(|id| Some((id.clone(), scripts.iter().find_map(|t| lua::extract_data_pack(t, id))?))).collect();
            let perspective = db.default_perspective();
            let mut root = db.players_scope(&perspective, &texts);
            root.data_pack = ids.first().and_then(|id| packs.get(id)).cloned();
            UiContext { db: db.clone(), perspective, root, packs }
        });
        for (with, sum) in total.iter_mut().enumerate() {
            let context = if with == 0 { None } else { context.as_ref() };
            if with == 1 && context.is_none() {
                continue;
            }

            let start = Instant::now();
            let out = layout_with(&d, &LayoutInputs { cats: &cats, screen: None, load: &load, preview_lists: true, loc: &texts, context });
            let seconds = start.elapsed().as_secs_f32();
            sum.components += out.guids.len();
            sum.pictures += out.items.iter().filter(|i| matches!(i.kind, DrawKind::Image { .. })).count();
            sum.texts += out.items.iter().filter(|i| matches!(i.kind, DrawKind::Text { .. })).count();
            sum.seconds += seconds;
            slowest.push((seconds, path.to_owned()));
            if out.rects.iter().any(|r| [r.x, r.y, r.w, r.h].iter().any(|v| !v.is_finite())) {
                failed.push(format!("{path}: a component at no finite place"));
            }

            let more = tree.as_ref().is_some_and(|t| t.children.iter().any(|c| !hidden(&d, &c.guid)));
            if with == 0 && more && out.guids.len() < 2 {
                failed.push(format!("{path}: only its root is drawn"));
            }
        }
    }

    let used = used.into_inner();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (path, found) in &used {
        let kind = if path.starts_with("ui/templates/") { "templates" } else { "embedded layouts" };
        *kinds.entry(kind).or_default() += 1;
        if found.is_none() {
            failed.push(format!("{path}: used, but in no pack"));
        }
    }

    for f in &failed {
        println!("FAIL {f}");
    }

    if list {
        slowest.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (s, p) in slowest.iter().take(10) {
            println!("{:.0} ms {p}", s * 1000.0);
        }
    }

    println!("{layouts} layouts, components up to {deepest} deep, using {kinds:?}, {} scripts that publish data", scripts.len());
    for (what, d) in ["as written", "with contexts"].iter().zip(&total).filter(|(_, d)| d.components > 0) {
        println!("{what}: {} components, {} pictures, {} texts in {:.1} s", d.components, d.pictures, d.texts, d.seconds);
    }

    if layouts == 0 || !failed.is_empty() {
        println!("{} failures", failed.len());
        std::process::exit(1);
    }
}

/// Whether the component of a GUID or the state it is drawn in is written as hidden.
fn hidden(d: &XmlDoc, guid: &str) -> bool {
    let ix = twui::TwuiIndex::of(d);
    let Some(&comp) = ix.comps.get(guid) else { return true };
    let off = |e: usize| ["visible", "is_visible"].iter().any(|k| d.get(e, k).as_deref() == Some("false"));
    let states = d.elements()[comp].children.iter().filter(|&&c| d.elements()[c].name == "states");
    off(comp) || states.flat_map(|&s| &d.elements()[s].children).any(|&s| off(s))
}
