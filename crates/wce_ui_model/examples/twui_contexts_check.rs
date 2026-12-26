//! What the expressions of the game's `.twui.xml` layouts come to for the default player, by the callback that holds them: how many are decided
//! and how many stay undecided (the layout's own text, picture or visibility stands). An undecided one is no fault: most ask for the state
//! of a running game. Fails when the tables, texts or scripts are not read, or nothing at all is decided for a kind of callback.
//!
//!   WCE_GAME_KEY=three_kingdoms cargo run --release -p wce_ui_model --example twui_contexts_check -- --game <game folder>
//!       --schema <rpfm's schema of the game> [--list]

use std::collections::BTreeMap;

use wce_formats::xml_doc::{XmlDoc, decode_entities};
use wce_ui_model::cco::{eval_condition, eval_image_setter, eval_text_label};
use wce_ui_model::ui_db::UiDb;
use wce_ui_model::{loc, lua};
use wce_vfs::Vfs;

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
    let schema = schema.expect("--schema <file>");
    let vfs = Vfs::mount(&wce_vfs::Config::new(game, wce_vfs::GameProfile::from_env().clone())).expect("mount");
    let texts = loc::load_loc(&vfs);
    let db = UiDb::load(&vfs, std::path::Path::new(&schema), &texts);
    let scripts: Vec<String> = vfs
        .list("script/", ".lua")
        .into_iter()
        .filter_map(|p| vfs.read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|t| t.contains(lua::PUBLISH))
        .collect();
    let scope = db.players_scope(&db.default_perspective(), &texts);

    // By callback: true, false (or a text), undecided.
    let mut counts: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    let (mut layouts, mut ids, mut published) = (0, 0, 0);
    for path in vfs.list("ui/", ".twui.xml") {
        let Some(d) = vfs.read(path).ok().and_then(|b| XmlDoc::parse(b).ok()) else { continue };
        layouts += 1;
        for (i, el) in d.elements().iter().enumerate() {
            if el.name == "property" && d.get(i, "name").as_deref() == Some("script_id") {
                let id = d.get(i, "value").unwrap_or_default();
                ids += 1;
                published += usize::from(scripts.iter().any(|t| lua::extract_data_pack(t, &id).is_some()));
            }

            if el.name != "callback_with_context" {
                continue;
            }

            let Some(f) = d.get(i, "context_function_id") else { continue };
            let f = String::from_utf8_lossy(&decode_entities(f.as_bytes())).into_owned();
            let id = d.get(i, "callback_id").unwrap_or_default();
            let (kind, value) = match id.as_str() {
                "ContextVisibilitySetter" => ("visibility", eval_condition(&f, &scope).map(|v| v.to_string())),
                "ContextTrashOnCondition" => ("trash", eval_condition(&f, &scope).map(|v| v.to_string())),
                "ContextTextLabel" => ("text", eval_text_label(&f, &scope, Some(&texts))),
                "ContextImageSetter" => ("image", eval_image_setter(&f, &scope)),
                _ => continue,
            };
            let at = match value.as_deref() {
                Some("false") => 1,
                Some(_) => 0,
                None => 2,
            };
            counts.entry(kind).or_default()[at] += 1;
            if list && let Some(v) = &value {
                println!("{kind}: {} = {v}", f.replace(['\r', '\n'], " "));
            }
        }
    }

    println!(
        "{layouts} layouts; {} loc strings, {} factions, {} campaigns, {} court titles, {} effect bundles; {published} of {ids} script ids \
         published as a table by {} scripts",
        texts.len(),
        db.factions.len(),
        db.campaigns.len(),
        db.posts.len(),
        db.effects.bundles.len(),
        scripts.len()
    );
    for (kind, [yes, no, open]) in &counts {
        println!("{kind}: {} decided ({no} of them false), {open} undecided", yes + no);
    }

    let read = !texts.is_empty() && !db.factions.is_empty() && !db.campaigns.is_empty() && !db.posts.is_empty() && published > 0;
    if !read || counts.len() < 4 || counts.values().any(|[yes, no, _]| yes + no == 0) {
        println!("FAIL");
        std::process::exit(1);
    }
}
