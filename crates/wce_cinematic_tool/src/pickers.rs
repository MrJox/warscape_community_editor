//! Choosing game data from lists instead of typing keys: the game's shared lists (`wce_game_lists`: units, factions, cards...) and
//! the Cinematic tool's own (weather files, VFX, sound and music events, animation slots, battle maps and tiles), read from the packs
//! once a mount; the pickers that show them are `wce_editor::pickers`' (a combo with a filter: typing narrows the list, names first,
//! keys after), and here the one with a play button for sounds.

use std::collections::{BTreeMap, BTreeSet};

use wce_audio::library::SoundLibrary;
use wce_cinematic::scene::AUTO_SLOT;
use wce_editor::gui;
use wce_vfs::files::Files;

pub use wce_editor::pickers::{Filters, Item, item_picker as picker, item_picker_of as picker_of};
pub use wce_editor::unit_cards::Cards;

/// The game's lists the Cinematic tool picks from: the shared ones (`wce_game_lists`: units, factions, cards...), read through, and its
/// own (weather files, VFX, battle maps and tiles, sound and music events, music moods, matched combat).
#[derive(Clone, Debug, Default)]
pub struct GameLists {
    pub game: wce_game_lists::GameLists,
    pub environments: Vec<Item>,
    pub vfx: Vec<Item>,
    pub battle_maps: Vec<Item>,
    /// The battle tiles of the packs (their folders: `terrain/tiles/battle/<set>/<tile>/<variation>`), named by their path's parts.
    pub battle_tiles: Vec<Item>,
    /// Filled once the sound library is there.
    pub sound_events: Vec<Item>,
    pub music_events: Vec<Item>,
    /// The game's music moods (`music_set_*` events), by group.
    pub moods: Vec<wce_cinematic::music::Mood>,
    /// The game's matched-combat pairs: men on foot, riders and animals.
    pub matched: Vec<wce_cinematic::matched::MatchedPair>,
}

impl std::ops::Deref for GameLists {
    type Target = wce_game_lists::GameLists;

    fn deref(&self) -> &Self::Target {
        &self.game
    }
}

impl std::ops::DerefMut for GameLists {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.game
    }
}

/// A unit's animation slots as picker items, grouped (idle, movement, combat, death, morale and gestures, other) and named for
/// reading, `AUTO` first. Without the unit's own (its men not loaded yet): the common ones.
pub fn slot_items(own: Option<&[String]>) -> Vec<Item> {
    let slots: Vec<String> = match own {
        Some(s) if !s.is_empty() => s.to_vec(),
        _ => SLOTS.iter().map(|s| (*s).to_owned()).collect(),
    };
    // By family: a numbered set of variants is one entry (its variants spread over the men; the key can name one).
    let mut families: BTreeMap<String, usize> = BTreeMap::new();
    for s in slots.iter().filter(|s| *s != AUTO_SLOT && !s.starts_with("HAND_POSE")) {
        *families.entry(wce_cinematic::scene::slot_family(s).to_owned()).or_default() += 1;
    }
    let mut list: Vec<(String, usize)> = families.into_iter().collect();
    list.sort_by(|a, b| slot_group(&a.0).0.cmp(&slot_group(&b.0).0).then_with(|| a.0.cmp(&b.0)));
    // A section's gap gives the unit back to its movement: no `AUTO` to pick.
    let mut out = vec![];
    out.extend(list.into_iter().map(|(f, n)| {
        let more = if n > 1 { format!(", {n} variants") } else { String::new() };
        Item { name: format!("{}: {}{more}", slot_group(&f).1, slot_label(&f)), key: f }
    }));
    out
}

/// The group a slot is listed under (its order, its name).
fn slot_group(slot: &str) -> (u8, &'static str) {
    let s = slot.strip_prefix("RIDER_").unwrap_or(slot);
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&["STAND", "IDLE"]) {
        (0, "Idle")
    } else if has(&["WALK", "RUN", "CHARGE", "TURN", "MOVE", "JOG", "SPRINT", "STRAFE"]) {
        (1, "Movement")
    } else if has(&["ATTACK", "COMBAT", "DEFEND", "BLOCK", "PARRY", "FIRE", "SHOOT", "RELOAD", "AIM", "THROW", "HIT", "SPEAR", "SWORD"]) {
        (2, "Combat")
    } else if has(&["DIE", "DEATH", "DEAD", "DYING", "KNOCKED", "FALL"]) {
        (3, "Death")
    } else if has(&["TAUNT", "CELEBRATE", "CHEER", "SALUTE", "PANIC", "ROUT", "KNEEL", "PRAY", "CHANT", "SHOUT", "FLEE", "MORALE", "WAVE"])
    {
        (4, "Morale and gestures")
    } else {
        (5, "Other")
    }
}

/// A slot for reading: `RIDER_ATTACK_1` -> "Attack 1 (riding)".
fn slot_label(slot: &str) -> String {
    let (s, riding) = match slot.strip_prefix("RIDER_") {
        Some(s) => (s, true),
        None => (slot, false),
    };
    let mut words = s.to_lowercase().replace('_', " ");
    if let Some(c) = words.get(..1) {
        words = c.to_uppercase() + &words[1..];
    }
    if riding { format!("{words} (riding)") } else { words }
}

/// Where an action key's animation plays, for its tooltip.
/// What a kind of `battle_personalities` man is called.
pub fn personality_kind(kind: &str) -> &str {
    match kind {
        "officer" => "Officer",
        "standard_bearer" => "Standard bearer",
        "musician" => "Musician",
        other => other,
    }
}

/// The characters a unit can be: its men (empty key), every `battle_personalities` man by kind, then the generals' battle variants.
pub fn character_items(catalog: &wce_render::unit_catalog::UnitCatalog) -> Vec<Item> {
    use wce_cinematic::scene::{CHARACTER_PERSONALITY, CHARACTER_UNIFORM};
    let mut people: Vec<Item> = catalog
        .personalities
        .iter()
        .map(|(k, p)| Item { key: format!("{CHARACTER_PERSONALITY}{k}"), name: format!("{}: {k}", personality_kind(&p.kind)) })
        .collect();
    people.sort_by(|a, b| a.name.cmp(&b.name));
    let generals = catalog.uniforms.iter().map(|v| Item { key: format!("{CHARACTER_UNIFORM}{v}"), name: format!("General: {v}") });
    std::iter::once(Item { key: String::new(), name: "Its men".into() }).chain(people).chain(generals).collect()
}

/// A character's name in its picker.
pub fn character_name(catalog: Option<&wce_render::unit_catalog::UnitCatalog>, character: &str) -> String {
    use wce_cinematic::scene::{CHARACTER_PERSONALITY, CHARACTER_UNIFORM};
    if let Some(k) = character.strip_prefix(CHARACTER_PERSONALITY) {
        let kind = catalog.and_then(|c| c.personalities.get(k)).map_or("Character", |p| personality_kind(&p.kind));
        format!("{kind}: {k}")
    } else if let Some(v) = character.strip_prefix(CHARACTER_UNIFORM) {
        format!("General: {v}")
    } else {
        "Its men".into()
    }
}

pub fn slot_tip(slot: &str) -> &'static str {
    if wce_cinematic::scene::slot_family(slot) == "TAUNT" || slot == AUTO_SLOT || slot == "STAND" {
        "The animation the whole unit plays from here; plays in the editor, exported clips and the battle"
    } else {
        "The animation the whole unit plays from here; plays in the editor and exported clips (a battle's Lua can't)"
    }
}

/// A key's slot the unit hasn't (its men loaded; `AUTO` always has a meaning).
pub fn slot_missing(slot: &str, own: Option<&[String]>) -> bool {
    !slot.is_empty()
        && slot != AUTO_SLOT
        && !slot.starts_with(wce_cinematic::scene::FILE_SLOT)
        && own.is_some_and(|s| {
            // A rider's list is his riding slots alone (`RIDER_`, `VO_RIDER_`, `WAVERING_RIDER_`); a mount's has none of them.
            let mounted = s.iter().all(|x| x.contains("RIDER_"));
            let stance = wce_cinematic::scene::Stance { mounted, missile: false };
            !s.is_empty() && wce_cinematic::scene::resolve_slot(slot, s, stance).is_empty()
        })
}

/// Every slot a unit's animation fragments commonly have, for the action keys.
pub const SLOTS: &[&str] = &[
    "AUTO",
    "STAND",
    "STAND_IDLE_1",
    "WALK",
    "RUN",
    "CHARGE",
    "ATTACK_1",
    "ATTACK_2",
    "ATTACK_3",
    "DEFEND_1",
    "FIRE",
    "RELOAD",
    "TAUNT",
    "CELEBRATE",
    "CHEER",
    "SALUTE",
    "DIE",
    "DIE_FRONT",
    "DIE_BACK",
    "KNOCKED_BACK",
    "PANIC",
    "ROUT",
    "KNEEL",
    "PRAY",
];

fn folder_items(files: &dyn Files, prefix: &str, ext: &str) -> Vec<Item> {
    files.list(prefix, ext).into_iter().map(|p| Item { name: p.clone(), key: p }).collect()
}

impl GameLists {
    /// Reads the lists (a second or two: on a worker).
    pub fn load(files: &dyn Files) -> Self {
        let mut g = Self::default();
        if let Ok(bytes) = files.read(wce_cinematic::matched::MATCHED_COMBAT_FILE) {
            g.matched = wce_cinematic::matched::parse(&String::from_utf8_lossy(&bytes));
        }
        g.game = wce_game_lists::GameLists::load(files);
        g.environments = folder_items(files, "weather/", ".environment");
        g.vfx = files
            .list("vfx/", ".xml")
            .into_iter()
            .filter(|p| p.matches('/').count() == 1)
            .map(|p| {
                let k = p.trim_start_matches("vfx/").trim_end_matches(".xml").to_owned();
                Item { name: k.clone(), key: k }
            })
            .collect();
        let maps: BTreeSet<String> = files
            .list("terrain/battles/", "")
            .into_iter()
            .filter_map(|p| p.strip_prefix("terrain/battles/").and_then(|r| r.split('/').next()).map(str::to_owned))
            .collect();
        g.battle_maps = maps.into_iter().map(|m| Item { name: m.clone(), key: m }).collect();
        let mut tiles: Vec<String> = files
            .list("terrain/tiles/battle/", "/definition.xml")
            .into_iter()
            .filter_map(|p| p.strip_suffix("/definition.xml").map(str::to_owned))
            .filter(|f| !f.contains("/_"))
            .collect();
        tiles.sort();
        tiles.dedup();
        g.battle_tiles =
            tiles.into_iter().map(|f| Item { name: f.trim_start_matches("terrain/tiles/battle/").replace('/', " / "), key: f }).collect();
        g
    }

    /// The named events of the sound banks (sound and music split by name).
    pub fn add_events(&mut self, lib: &SoundLibrary) {
        let mut events: BTreeMap<String, ()> = BTreeMap::new();
        for b in &lib.banks {
            for o in b.bank.objects().iter().filter(|o| o.kind == 4) {
                if let Some(name) = lib.names.get(o.id) {
                    events.insert(name.to_owned(), ());
                }
            }
        }
        let (music, sound): (Vec<String>, Vec<String>) = events.into_keys().partition(|n| n.to_lowercase().contains("music"));
        self.sound_events = sound.into_iter().map(|n| Item { name: n.clone(), key: n }).collect();
        self.music_events = music.into_iter().map(|n| Item { name: n.clone(), key: n }).collect();
        self.moods = wce_cinematic::music::moods(lib);
    }
}

/// [`picker`] with a play button on every row (sounds): the row whose button was clicked goes in `play`.
pub fn picker_audible(
    filters: &mut Filters,
    id: &str,
    shown: &str,
    items: &[Item],
    width: f32,
    play: &mut Option<String>,
) -> Option<String> {
    let mut picked = None;
    gui::set_next_item_width(width);
    if gui::begin_combo(&format!("##{id}"), shown) {
        let filter = filters.get_mut(id);
        if gui::is_window_appearing() {
            gui::set_keyboard_focus_here(0);
        }
        gui::set_next_item_width(-1.0);
        gui::input_text(&format!("##{id}_filter"), Some("type to search; the triangle plays it"), filter, 128, 0);
        let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let shown_items: Vec<&Item> = items
            .iter()
            .filter(|i| {
                let hay = format!("{} {}", i.name.to_lowercase(), i.key.to_lowercase());
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        if shown_items.is_empty() {
            gui::text_disabled(if items.is_empty() { "Loading..." } else { "Nothing matches" });
        }
        gui::clipped(shown_items.len(), |k| {
            let i = shown_items[k];
            if gui::small_button(&format!("{}##play{k}", wce_editor::icons::PLAY)) {
                *play = Some(i.key.clone());
            }
            gui::same_line();
            if gui::selectable(&format!("{}##{k}", i.name), i.key == shown, 0) {
                picked = Some(i.key.clone());
            }
        });
        gui::end_combo();
    }
    picked
}
