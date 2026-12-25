//! The keyed scene (docs/plans/cinematic.md, step 3): one model for both outputs. A project holds the battle's setup, the units
//! on the field, the cutscene clips (each its own timeline) and the battle logic. Every value that changes over time is a key on
//! a track: `eval::evaluate(project, clip, t)` is a pure function of them, so moving the timeline gives the same scene every time.
//!
//! Space is the battle's: metres, x across, z forward (the battle XML's `position x / y`), y up (the Lua camera's `v(x, y, z)`).
//! Times are seconds from the clip's start.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The file format's version (`project.json`).
/// 2 (2026-11-28): cameras keyed by channel (location, rotation, lens), animation keys as sections with a length. Format 1 is read
/// and converted.
pub const FORMAT: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    /// The game profile's key ("attila").
    pub game: String,
    pub map: MapPlacement,
    pub battle: BattleSetup,
    pub armies: Vec<Army>,
    pub units: Vec<SceneUnit>,
    pub clips: Vec<Clip>,
    /// Text in every language: text id -> language -> text (subtitles, the battle's name and description...).
    #[serde(default)]
    pub texts: BTreeMap<String, BTreeMap<String, String>>,
    /// The battle logic (step 7): nodes and links, kept as written until the graph editor exists.
    #[serde(default)]
    pub logic: LogicGraph,
    /// Ids handed out so far (units, clips, tracks).
    #[serde(default)]
    pub next_id: u32,
}

/// Where the battle is: a position on the campaign map (the battle XML's `tile_map_position`, 0 to 1 of the map), or one battle tile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapPlacement {
    /// The campaign map folder (`main_attila_map`).
    pub campaign_map: String,
    pub position: [f32; 2],
    /// The playable area's side, metres.
    pub playable_area: f32,
    /// A battle tile's folder (`terrain/tiles/battle/plains/8x8/8x8_aa`): the battle is fought on that tile alone, not at the map
    /// position. Empty: the map position.
    #[serde(default)]
    pub tile: String,
    /// The battle map is fought whole, as vanilla's historical battles are (`terrain/battles/catalaunian_plains/`, made in TEd): its
    /// name alone, no position.
    #[serde(default)]
    pub whole_map: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BattleSetup {
    /// The `battles` row's key and the script folder's name.
    pub key: String,
    /// Text ids (in `Project::texts`) of the menu's name and description.
    pub title_text: String,
    pub description_text: String,
    pub year: i32,
    /// `Summer`, `Winter`...
    pub season: String,
    /// `day`, `night`...
    pub time_of_day: String,
    /// `dry`, `rain`, `snow`...
    pub precipitation: String,
    /// `land_normal`...
    pub battle_type: String,
    pub duration_s: f32,
    /// The weather file at the start (`Weather\...\x.environment`); keys of a clip's weather track can change it in a movie.
    pub environment: String,
    pub wind: [f32; 2],
    /// The Historical Battles map's pixel position (`historical_battles_ui_locations`).
    pub menu_position: [i32; 2],
}

/// One side's army (the battle XML's `alliance` > `army`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Army {
    pub alliance: u32,
    pub faction: String,
    pub deployment_centre: [f32; 2],
    pub deployment_size: [f32; 2],
    pub deployment_orientation: f32,
    /// The player's army (exactly one).
    #[serde(default)]
    pub player: bool,
}

/// A unit on the field: what the battle XML places and what the clips animate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneUnit {
    pub id: u32,
    pub name: String,
    /// `main_units` key.
    pub unit: String,
    /// Index into `Project::armies`.
    pub army: usize,
    /// Its place and facing at the battle's start (radians, 0 = +z).
    pub start: [f32; 2],
    pub facing: f32,
    /// Formation width, metres.
    pub width: f32,
    /// Men in a movie; in a battle "start with N men" through `kill_number_of_men` (docs/plans/cinematic.md, 1.3).
    pub men: u32,
    /// The variation seed (each man's looks and animation phase).
    pub seed: u32,
    #[serde(default)]
    pub general: bool,
    /// Its command group (officers, standard bearer, musician: the unit's `land_units_officers`) drawn at their places in a movie.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub command: bool,
    /// The command group's men left out (their places in `CommandGroup::men`'s order): a unit without its standard bearer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_hidden: Vec<u32>,
    /// A character alone in its place, its men aside, in a movie ([`CHARACTER_PERSONALITY`] or [`CHARACTER_UNIFORM`] and the key);
    /// empty: the unit's men. A battle has the unit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub character: String,
}

impl SceneUnit {
    /// What its animation slots are known by: [`slots_key`].
    pub fn slots_key(&self) -> std::borrow::Cow<'_, str> {
        slots_key(&self.unit, &self.character)
    }
}

/// What a unit's animation slots are known by: its kind; for a character on animations of his own (a `battle_personalities` row) him
/// in his unit, as an officer who leads both foot and horse has a rider's slots only in the horse.
pub fn slots_key<'a>(unit: &'a str, character: &str) -> std::borrow::Cow<'a, str> {
    if character.starts_with(CHARACTER_PERSONALITY) { format!("{character}@{unit}").into() } else { unit.into() }
}

/// A character that is a `battle_personalities` row: `personality:<key>`.
pub const CHARACTER_PERSONALITY: &str = "personality:";
/// A character that is a general's battle variant (`agent_uniforms.battle_filename`), on the unit's animations: `uniform:<variant>`.
pub const CHARACTER_UNIFORM: &str = "uniform:";

fn is_true(b: &bool) -> bool {
    *b
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub name: String,
    pub length: f64,
    pub fps: u32,
    pub tracks: Vec<Track>,
    #[serde(default = "yes")]
    pub skippable: bool,
    /// Movies: each frame the average of sub-frames over a 180 degree shutter (no game shader does it: a deviation the user
    /// approved, 2026-11-20). Off by default.
    #[serde(default)]
    pub motion_blur: bool,
    /// Movies: blood on the men and their sprays, the limbs their clips cut off (the game's own option is `gfx_blood_effects`).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub gore: bool,
    /// Movies: men set on fire, by their keys or their clips.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub burning: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub muted: bool,
    pub content: TrackContent,
}

/// How a value goes from one key to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interp {
    /// Holds until the next key.
    Step,
    Linear,
    /// Smooth through the keys (Catmull-Rom for points, smoothstep for numbers).
    #[default]
    Smooth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum TrackContent {
    /// A camera: an object of the scene (its location, rotation and lens keyed apart: [`crate::camera`]). A clip may have several;
    /// the Camera Cuts say which one is live when.
    Camera(crate::camera::CameraRig),
    /// The Camera Cuts (Unreal's): from each cut on, the camera it names (a Camera track's id) is the one the clip shows. Without
    /// cuts: the first camera.
    Cuts {
        cuts: Vec<CutKey>,
    },
    Unit {
        unit: u32,
        path: Vec<PathKey>,
        actions: Vec<ActionKey>,
        men: Vec<MenKey>,
        visible: Vec<VisibleKey>,
        /// Mounted or dismounted from each key on (a mounted unit's men without their mounts, on foot); none: mounted.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mount: Vec<MountKey>,
        /// The weapon in hand from each key on (a fragment of the unit's table); none: the unit's default (its missile weapon if it
        /// has one).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        weapon: Vec<WeaponKey>,
        /// The mounts' own sections (slots of the mount's table); where there is none, the mount follows its rider.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mount_actions: Vec<ActionKey>,
        /// The rows' own sections, front row first; where a row has none, it plays the unit's. As many lanes as the user split.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rows: Vec<Vec<ActionKey>>,
        /// The command group's own animations and weapons, a lane pair for each kind of its men the user split out. Movies only.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        command_lanes: Vec<CommandLane>,
        /// How bloodied its men are at least, 0 to 1; what their clips bloody them comes to more. Movies only.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        blood: Vec<ScalarKey>,
        /// How charred its men are, 0 to 1; they burn while it isn't 0. Movies only.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        burn: Vec<ScalarKey>,
    },
    Sound {
        events: Vec<SoundEvent>,
    },
    Music {
        cues: Vec<MusicCue>,
    },
    Subtitles {
        lines: Vec<SubtitleLine>,
    },
    Vfx {
        instances: Vec<VfxInstance>,
    },
    /// 0 clear, 1 black.
    Fade {
        keys: Vec<ScalarKey>,
    },
    /// 0 none, 1 the cinematic bars.
    Letterbox {
        keys: Vec<ScalarKey>,
    },
    DepthOfField {
        keys: Vec<DofKey>,
    },
    Weather {
        keys: Vec<WeatherKey>,
    },
}

/// A cut to a camera (a Camera track's id) at `t`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutKey {
    pub t: f64,
    pub camera: u32,
}

/// Format 1's camera key: a place, the point looked at and a field of view keyed together (read and converted into a
/// [`crate::camera::CameraRig`]'s channels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraKey {
    pub t: f64,
    pub position: [f32; 3],
    pub target: [f32; 3],
    /// Vertical field of view, degrees (the Lua `move_to`'s unit).
    pub fov: f32,
    #[serde(default)]
    pub interp: Interp,
}

/// Movement: from one key to the next along a line or a smooth path. The gait follows from the speed unless `gait` says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathKey {
    pub t: f64,
    pub position: [f32; 2],
    #[serde(default)]
    pub interp: Interp,
    #[serde(default)]
    pub gait: Option<Gait>,
    /// No start, stop or gait-change animation here: the unit sets off, stops or changes gait at once.
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_transition: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gait {
    Walk,
    Run,
    Charge,
}

/// An animation section (Unreal's): an animation slot (`STAND`, `ATTACK_1`, `CELEBRATE`...) or a file played from `t` for `length`
/// seconds, once (its last frame held to the end) or looped. Outside every section the unit's movement animates it. Sections that
/// meet or overlap play as one sequence, each blending into the next where it starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionKey {
    pub t: f64,
    /// A slot of the unit's animations (or its family), or `file:<a .anim of the packs>` (a matched combat's clip).
    pub slot: String,
    /// Where the animation's root goes in the unit's frame: x and z (metres) and a turn (degrees). A matched combat's two clips share
    /// one space; their keys place each pair where the fighters are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 3]>,
    /// How long the section plays (seconds of the scene). Format 1's keys played until the next key: 0 there, converted on open.
    #[serde(default)]
    pub length: f64,
    /// Plays the animation over and over for the section's length (off: once, its last frame held).
    #[serde(default, skip_serializing_if = "is_false")]
    pub looped: bool,
    /// Seconds into the animation where the section starts (trimmed off its front).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: f32,
    /// The animation's speed (1: as made).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub rate: f32,
}

impl ActionKey {
    /// A section of `slot` at `t`, `length` long, played once at its own speed.
    pub fn new(t: f64, slot: &str, length: f64) -> Self {
        Self { t, slot: slot.to_owned(), place: None, length, looped: false, offset: 0.0, rate: 1.0 }
    }

    pub fn end(&self) -> f64 {
        self.t + self.length
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

/// The prefix of an action key's slot naming an animation file of the packs.
pub const FILE_SLOT: &str = "file:";

pub const AUTO_SLOT: &str = "AUTO";

/// A slot's family: its name without a trailing variant number (`CELEBRATE_3` -> `CELEBRATE`, `STAND` -> `STAND`). An action key may
/// name a family (its variants spread over the men) or one slot.
pub fn slot_family(slot: &str) -> &str {
    match slot.rsplit_once('_') {
        Some((head, n)) if !head.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => slot,
    }
}

/// The slots an action key's slot plays among a unit's: itself when the unit has it, else its family's variants in order (none: the
/// unit has neither).
pub fn slot_variants<'a>(slot: &str, own: &'a [String]) -> Vec<&'a str> {
    if let Some(s) = own.iter().find(|s| *s == slot) {
        return vec![s.as_str()];
    }
    let mut v: Vec<&str> = own.iter().map(String::as_str).filter(|s| slot_family(s) == slot && *s != slot).collect();
    v.sort_by_key(|s| s.rsplit_once('_').and_then(|(_, n)| n.parse::<u32>().ok()).unwrap_or(0));
    v
}

/// The slots a mounted man plays for a key's slot, in order of preference: his `RIDER_` ones (the movement's gaits as the horse's:
/// walk, canter, gallop; the movement's transitions as the riders' that exist), then `RIDER_<slot>`. Never the slot on foot: a rider
/// playing a clip of his table's unarmed fragment on foot looks dismounted. A slot already a rider's (`RIDER_`, `VO_RIDER_`,
/// `WAVERING_RIDER_`) is itself. A start or a turn into a walk has no rider's clip: nothing.
pub fn rider_slots(slot: &str) -> Vec<String> {
    if slot.contains("RIDER_") {
        return vec![slot.to_owned()];
    }
    let gait: &[&str] = match slot_family(slot) {
        "STAND" => &["RIDER_STAND"],
        "WALK" => &["RIDER_WALK"],
        "RUN" => &["RIDER_CANTER", "RIDER_TROT"],
        "CHARGE" => &["RIDER_CHARGE", "RIDER_GALLOP"],
        "WALK_TO_STAND" => &["RIDER_WALK_TO_STAND"],
        "RUN_TO_STAND" => &["RIDER_CANTER_TO_STAND", "RIDER_TROT_TO_STAND"],
        "WALK_TO_RUN" => &["RIDER_WALK_TO_TROT"],
        "RUN_TO_WALK" => &["RIDER_TROT_TO_WALK"],
        "STAND_TO_WALK" => return vec![],
        s if s.starts_with("TURN_") && s.contains("_TO_WALK_") => return vec![],
        _ => &[],
    };
    let mut out: Vec<String> = gait.iter().map(|s| (*s).to_owned()).collect();
    out.push(format!("RIDER_{slot}"));
    out
}

/// A man on foot in missile stance plays a slot's `SHOOT_` one where he has it: standing, walking, running, their idles, transitions
/// and turns (`STAND` as `SHOOT_STAND`, `WALK_TO_STAND` as `SHOOT_WALK_TO_SHOOT_STAND`, `TURN_LEFT_90` as `SHOOT_TURN_LEFT_90`).
pub fn missile_slot(slot: &str) -> Option<String> {
    let shoot = |s: &str| match s {
        "STAND" | "WALK" | "RUN" => Some(format!("SHOOT_{s}")),
        _ => None,
    };
    if shoot(slot_family(slot)).is_some() {
        return Some(format!("SHOOT_{slot}"));
    }
    if let Some(rest) = slot.strip_prefix("STAND_IDLE_") {
        return Some(format!("SHOOT_STAND_IDLE_{rest}"));
    }
    if let Some((a, b)) = slot.split_once("_TO_") {
        return Some(format!("SHOOT_{a}_TO_{}", shoot(b).unwrap_or_else(|| b.to_owned())));
    }
    slot.starts_with("TURN_").then(|| format!("SHOOT_{slot}"))
}

/// How a man holds himself, for [`resolve_slot`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stance {
    /// On a mount (his `RIDER_` slots).
    pub mounted: bool,

    /// His missile weapon out (his `SHOOT_` slots on foot).
    pub missile: bool,
}

/// What a key's slot plays among a man's slots: [`slot_variants`] of the slot, or for a rider of the first of [`rider_slots`] he has.
/// A man on foot (a rider dismounted too) plays a rider's slot's own: `RIDER_CELEBRATE_1` as `CELEBRATE_1`, the gaits as his; in missile
/// stance, its [`missile_slot`] first; one who hasn't a `SHOOT_` slot plays the plain one (an archer unit's standard bearer: `SHOOT_WALK` as
/// `WALK`). A man whose table has no `RIDER_` slot at all plays on foot even mounted (a chariot's crew).
pub fn resolve_slot<'a>(slot: &str, own: &'a [String], stance: Stance) -> Vec<&'a str> {
    let mounted = stance.mounted && own.iter().any(|s| s.starts_with("RIDER_"));
    if !mounted {
        let on_foot = match slot.strip_prefix("RIDER_") {
            Some("CANTER" | "TROT") => "RUN",
            Some("GALLOP") => "CHARGE",
            Some(s) => s,
            None => slot,
        };
        if stance.missile
            && let Some(shoot) = missile_slot(on_foot)
        {
            let v = slot_variants(&shoot, own);
            if !v.is_empty() {
                return v;
            }
        }
        let v = slot_variants(on_foot, own);
        return if v.is_empty() && on_foot.starts_with("SHOOT_") { slot_variants(&on_foot.replace("SHOOT_", ""), own) } else { v };
    }
    rider_slots(slot).iter().map(|s| slot_variants(s, own)).find(|v| !v.is_empty()).unwrap_or_default()
}

#[cfg(test)]
mod slot_tests {
    use super::{CHARACTER_PERSONALITY, SceneUnit, Stance, missile_slot, resolve_slot, slot_family, slot_variants};

    #[test]
    fn a_unit_of_before_has_its_command_group_and_no_character() {
        let json = r#"{"id":1,"name":"a","unit":"u","army":0,"start":[0,0],"facing":0,"width":10,"men":20,"seed":1}"#;
        let u: SceneUnit = serde_json::from_str(json).unwrap();
        assert!(u.command && u.character.is_empty());
        assert_eq!(u.slots_key(), "u");
        let back = serde_json::to_string(&u).unwrap();
        assert!(!back.contains("command") && !back.contains("character"), "defaults are left out: {back}");
        let officer = SceneUnit { character: format!("{CHARACTER_PERSONALITY}rom_officer"), ..u };
        assert_eq!(officer.slots_key(), "personality:rom_officer@u", "a character on his own animations");
    }

    #[test]
    fn a_rider_plays_his_own() {
        let own: Vec<String> =
            ["RUN_1", "RIDER_CANTER", "RIDER_CELEBRATE_1", "RIDER_CELEBRATE_2", "CELEBRATE_1"].map(str::to_owned).to_vec();
        let (riding, on_foot) = (Stance { mounted: true, missile: false }, Stance::default());
        assert_eq!(resolve_slot("RUN", &own, riding), ["RIDER_CANTER"]);
        assert_eq!(resolve_slot("CELEBRATE", &own, riding), ["RIDER_CELEBRATE_1", "RIDER_CELEBRATE_2"]);
        assert_eq!(resolve_slot("RUN", &own, on_foot), ["RUN_1"]);
        assert!(resolve_slot("CHARGE", &own, riding).is_empty());
        // Never his clip on foot while riding: a path's start has no rider's clip.
        let own: Vec<String> = ["STAND_TO_WALK", "RIDER_WALK", "RIDER_WALK_TO_STAND"].map(str::to_owned).to_vec();
        assert!(resolve_slot("STAND_TO_WALK", &own, riding).is_empty());
        assert!(resolve_slot("TURN_LEFT_TO_WALK_90", &own, riding).is_empty());
        assert_eq!(resolve_slot("WALK_TO_STAND", &own, riding), ["RIDER_WALK_TO_STAND"]);
        // Dismounted: a rider's slot as on foot.
        let own: Vec<String> = ["RUN_1", "CELEBRATE_1", "RIDER_CANTER"].map(str::to_owned).to_vec();
        assert_eq!(resolve_slot("RIDER_CANTER", &own, on_foot), ["RUN_1"]);
        assert_eq!(resolve_slot("RIDER_CELEBRATE_1", &own, on_foot), ["CELEBRATE_1"]);
    }

    #[test]
    fn an_archer_in_missile_stance_plays_his_shoot_slots() {
        let own: Vec<String> =
            ["STAND", "SHOOT_STAND", "SHOOT_STAND_IDLE_1", "SHOOT_WALK_1", "SHOOT_WALK_TO_SHOOT_STAND", "WALK_1", "ATTACK_1"]
                .map(str::to_owned)
                .to_vec();
        let shooting = Stance { mounted: false, missile: true };
        assert_eq!(resolve_slot("STAND", &own, shooting), ["SHOOT_STAND"]);
        assert_eq!(resolve_slot("WALK", &own, shooting), ["SHOOT_WALK_1"]);
        assert_eq!(resolve_slot("WALK_TO_STAND", &own, shooting), ["SHOOT_WALK_TO_SHOOT_STAND"]);
        assert_eq!(resolve_slot("ATTACK", &own, shooting), ["ATTACK_1"], "no shoot slot: his own");
        assert_eq!(resolve_slot("STAND", &own, Stance::default()), ["STAND"]);
        // The unit's standard bearer has none of them.
        let bearer: Vec<String> = ["STAND", "WALK_1", "WALK_TO_STAND"].map(str::to_owned).to_vec();
        assert_eq!(resolve_slot("SHOOT_WALK", &bearer, Stance::default()), ["WALK_1"]);
        assert_eq!(resolve_slot("SHOOT_WALK_TO_SHOOT_STAND", &bearer, Stance::default()), ["WALK_TO_STAND"]);
        assert_eq!(missile_slot("TURN_LEFT_TO_WALK_90").as_deref(), Some("SHOOT_TURN_LEFT_TO_WALK_90"));
        assert_eq!(missile_slot("STAND_TO_WALK").as_deref(), Some("SHOOT_STAND_TO_SHOOT_WALK"));
        assert_eq!(missile_slot("RUN_TO_STAND").as_deref(), Some("SHOOT_RUN_TO_SHOOT_STAND"));
        assert_eq!(missile_slot("WALK_2").as_deref(), Some("SHOOT_WALK_2"));
        assert_eq!(missile_slot("STAND_IDLE_3").as_deref(), Some("SHOOT_STAND_IDLE_3"));
    }

    #[test]
    fn families_and_variants() {
        assert_eq!(slot_family("CELEBRATE_10"), "CELEBRATE");
        assert_eq!(slot_family("STAND"), "STAND");
        assert_eq!(slot_family("RAMP_JUMP_TAKEOFF3"), "RAMP_JUMP_TAKEOFF3");
        let own: Vec<String> = ["CELEBRATE_10", "CELEBRATE_2", "CELEBRATE_1", "STAND", "TAUNT_1"].map(str::to_owned).to_vec();
        assert_eq!(slot_variants("CELEBRATE", &own), ["CELEBRATE_1", "CELEBRATE_2", "CELEBRATE_10"]);
        assert_eq!(slot_variants("CELEBRATE_2", &own), ["CELEBRATE_2"]);
        assert_eq!(slot_variants("TAUNT", &own), ["TAUNT_1"]);
        assert!(slot_variants("CHEER", &own).is_empty());
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MenKey {
    pub t: f64,
    pub men: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisibleKey {
    pub t: f64,
    pub visible: bool,
}

/// From `t` on, a mounted unit rides (else it is dismounted: its men on foot, the mounts gone, as the game swaps them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MountKey {
    pub t: f64,
    pub mounted: bool,
}

/// From `t` on, the unit holds the weapon of a fragment of its table (empty: its default weapon).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeaponKey {
    pub t: f64,
    pub weapon: String,
}

/// The kinds of men in a command group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandKind {
    Officer,
    StandardBearer,
    Musician,
}

impl CommandKind {
    pub const ALL: [CommandKind; 3] = [CommandKind::Officer, CommandKind::StandardBearer, CommandKind::Musician];

    /// Its lane of sections' list name.
    pub fn list(self) -> &'static str {
        match self {
            CommandKind::Officer => "officers",
            CommandKind::StandardBearer => "standard_bearers",
            CommandKind::Musician => "musicians",
        }
    }

    /// Its weapon lane's list name.
    pub fn weapon_list(self) -> &'static str {
        match self {
            CommandKind::Officer => "officers_weapon",
            CommandKind::StandardBearer => "standard_bearers_weapon",
            CommandKind::Musician => "musicians_weapon",
        }
    }

    /// Whose lane a list is, its sections' or its weapon's.
    pub fn of_list(list: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.list() == list || k.weapon_list() == list)
    }
}

/// What one kind of a command group's men do apart from their unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandLane {
    pub kind: CommandKind,
    /// Their own sections; where there is none, they play the unit's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionKey>,
    /// Their weapon from each key on (a fragment of their own table; empty: their default); before the first, the unit's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weapon: Vec<WeaponKey>,
}

impl CommandLane {
    pub fn new(kind: CommandKind) -> Self {
        CommandLane { kind, actions: vec![], weapon: vec![] }
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.weapon.is_empty()
    }
}

/// The lists of a unit's track that hold weapon keys: the unit's, its command group's.
pub const WEAPON_LISTS: [&str; 4] = ["weapon", "officers_weapon", "standard_bearers_weapon", "musicians_weapon"];

/// The most row lanes a unit has.
pub const MAX_ROWS: usize = 12;

/// The lists of a unit's track that hold sections: its Animation lane, its mounts' lane, its row lanes, its command
/// group's lanes.
pub const SECTION_LISTS: [&str; 5 + MAX_ROWS] = [
    "actions",
    "mount_actions",
    "row1",
    "row2",
    "row3",
    "row4",
    "row5",
    "row6",
    "row7",
    "row8",
    "row9",
    "row10",
    "row11",
    "row12",
    "officers",
    "standard_bearers",
    "musicians",
];

/// A row lane's list name (row 0: the front row).
pub fn row_list(row: usize) -> Option<&'static str> {
    SECTION_LISTS.get(2 + row).copied().filter(|_| row < MAX_ROWS)
}

/// The row of a row lane's list name.
pub fn list_row(list: &str) -> Option<usize> {
    list.strip_prefix("row").and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=MAX_ROWS).contains(n)).map(|n| n - 1)
}

/// Added to a unit's key for its dismounted men: their speeds (the man's entity's) and their path's transitions (on foot).
pub const DISMOUNTED: &str = "#dismounted";

/// A Wwise event played at `t`, in the world when it has a position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundEvent {
    pub t: f64,
    pub event: String,
    #[serde(default)]
    pub position: Option<[f32; 3]>,
    #[serde(default = "one")]
    pub volume: f32,
}

fn one() -> f32 {
    1.0
}

/// Music: a Wwise event from `t`, until `stop` (or the clip's end), with fades in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicCue {
    pub t: f64,
    /// An event that plays music by itself (a mod's); empty with moods.
    pub event: String,
    /// The game's music by mood (`music::Mood`: `music_set_*` events, a group each): the battle plays them and its music follows;
    /// the editor renders the branch they lead to.
    #[serde(default)]
    pub moods: Vec<String>,
    #[serde(default)]
    pub stop: Option<f64>,
    #[serde(default)]
    pub fade_in: f32,
    #[serde(default)]
    pub fade_out: f32,
}

/// A subtitle line: a text id of `Project::texts`, shown from `t` to `end`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleLine {
    pub t: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VfxInstance {
    pub start: f64,
    pub end: f64,
    /// The vfx definition's key.
    pub vfx: String,
    pub position: [f32; 3],
    #[serde(default)]
    pub rotation_y: f32,
    #[serde(default = "one")]
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScalarKey {
    pub t: f64,
    pub value: f32,
    #[serde(default)]
    pub interp: Interp,
}

/// Depth of field: the battle camera's `change_depth_of_field` values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DofKey {
    pub t: f64,
    pub focus_distance: f32,
    pub focal_length: f32,
    pub blur_size: f32,
    #[serde(default)]
    pub interp: Interp,
}

/// The weather from `t`: between two keys the scene blends from one environment to the next (the editor's own rule; the game has
/// no such blend: movie only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeatherKey {
    pub t: f64,
    pub environment: String,
    #[serde(default)]
    pub interp: Interp,
}

/// The battle logic graph (step 7).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LogicGraph {
    pub nodes: Vec<LogicNode>,
    pub links: Vec<LogicLink>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogicNode {
    pub id: u32,
    /// The node's type (`event.battle_start`, `action.play_clip`...).
    pub kind: String,
    /// Its settings, by name.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    pub position: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogicLink {
    pub from: u32,
    pub from_pin: String,
    pub to: u32,
    pub to_pin: String,
}

impl Project {
    /// A new project: one army a side, no units, one empty intro clip of 10 s at 30 fps with a camera track.
    pub fn new(name: &str, game: &str) -> Self {
        let mut p = Self {
            format: FORMAT,
            name: name.to_owned(),
            game: game.to_owned(),
            map: MapPlacement {
                campaign_map: "main_attila_map".into(),
                position: [0.5, 0.5],
                playable_area: 1924.0,
                tile: String::new(),
                whole_map: false,
            },
            battle: BattleSetup {
                key: sanitize_key(name),
                title_text: "battle_title".into(),
                description_text: "battle_description".into(),
                year: 451,
                season: "Summer".into(),
                time_of_day: "day".into(),
                precipitation: "dry".into(),
                battle_type: "land_normal".into(),
                duration_s: 3600.0,
                // Vanilla's Catalaunian Plains weather: a sky and light from the start.
                environment: r"Weather\default\default\land\day\dry\evening_north_3.environment".into(),
                wind: [0.0, 9.0],
                menu_position: [300, 300],
            },
            armies: vec![
                Army {
                    alliance: 0,
                    faction: "att_fact_western_roman_empire".into(),
                    deployment_centre: [0.0, -368.0],
                    deployment_size: [832.0, 352.0],
                    deployment_orientation: 0.0,
                    player: true,
                },
                Army {
                    alliance: 1,
                    faction: "att_fact_hunni".into(),
                    deployment_centre: [0.0, 368.0],
                    deployment_size: [832.0, 352.0],
                    deployment_orientation: std::f32::consts::PI,
                    player: false,
                },
            ],
            units: vec![],
            clips: vec![],
            texts: BTreeMap::new(),
            logic: LogicGraph::default(),
            next_id: 1,
        };
        // Attila: vanilla's Catalaunian Plains map, whole (the campaign map's centre is the sea).
        if game == "attila" {
            p.map.campaign_map = "catalaunian_plains".into();
            p.map.whole_map = true;
        }
        p.texts.insert("battle_title".into(), BTreeMap::from([("en".into(), name.to_owned())]));
        p.texts.insert("battle_description".into(), BTreeMap::from([("en".into(), String::new())]));
        let camera = p.new_id();
        let clip = p.new_id();
        p.clips.push(Clip {
            id: clip,
            name: "Intro".into(),
            length: 10.0,
            fps: 30,
            tracks: vec![Track {
                id: camera,
                name: "Camera".into(),
                muted: false,
                content: TrackContent::Camera(crate::camera::CameraRig::default()),
            }],
            skippable: true,
            motion_blur: false,
            gore: true,
            burning: true,
        });
        p
    }

    pub fn new_id(&mut self) -> u32 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn unit(&self, id: u32) -> Option<&SceneUnit> {
        self.units.iter().find(|u| u.id == id)
    }

    pub fn clip(&self, id: u32) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn clip_mut(&mut self, id: u32) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }

    /// The text in a language, English when it has none.
    pub fn text(&self, id: &str, language: &str) -> Option<&str> {
        let t = self.texts.get(id)?;
        t.get(language).or_else(|| t.get("en")).map(String::as_str)
    }

    /// Sorts every track's keys by time (an edit may leave them out of order; evaluation expects them sorted) and converts format 1's
    /// cameras and animation keys.
    pub fn normalize(&mut self) {
        for clip in &mut self.clips {
            let end = clip.length;
            for track in &mut clip.tracks {
                track.content.sort();
                if let TrackContent::Unit { actions, .. } = &mut track.content {
                    sections_of_format_one(actions, end);
                }
            }
        }
    }

    /// A clip's Depth of field track (before 2026-12-09) becomes its cameras' depth of field channel: the keys copied into each of the
    /// clip's cameras that has none, the track removed. A clip without cameras keeps it (the evaluation still reads it).
    fn dof_onto_cameras(&mut self) {
        for clip in &mut self.clips {
            let keys: Vec<DofKey> = clip
                .tracks
                .iter()
                .filter(|t| !t.muted)
                .flat_map(|t| match &t.content {
                    TrackContent::DepthOfField { keys } => keys.clone(),
                    _ => vec![],
                })
                .collect();
            let has_dof = clip.tracks.iter().any(|t| matches!(t.content, TrackContent::DepthOfField { .. }));
            let cameras = clip.tracks.iter().filter(|t| matches!(t.content, TrackContent::Camera(_))).count();
            if !has_dof || cameras == 0 {
                continue;
            }
            for t in &mut clip.tracks {
                if let TrackContent::Camera(rig) = &mut t.content
                    && rig.dof.is_empty()
                {
                    rig.dof = keys.clone();
                }
            }
            clip.tracks.retain(|t| !matches!(t.content, TrackContent::DepthOfField { .. }));
        }
    }

    /// The project as written to `project.json`.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("a project always serialises");
        s.push('\n');
        s
    }

    /// # Errors
    ///
    /// Not a project, or of a later format.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut p: Project = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if p.format > FORMAT {
            return Err(format!("a project of format {} (this editor reads up to {FORMAT})", p.format));
        }
        let max = p
            .units
            .iter()
            .map(|u| u.id)
            .chain(p.clips.iter().map(|c| c.id))
            .chain(p.clips.iter().flat_map(|c| c.tracks.iter().map(|t| t.id)))
            .max();
        p.next_id = p.next_id.max(max.map_or(1, |m| m + 1));
        p.dof_onto_cameras();
        p.normalize();
        Ok(p)
    }
}

impl TrackContent {
    /// A unit's sections of a list of [`SECTION_LISTS`] (a row's or command group's lane the unit hasn't: none).
    pub fn sections(&self, list: &str) -> Option<&Vec<ActionKey>> {
        let TrackContent::Unit { actions, mount_actions, rows, command_lanes, .. } = self else { return None };
        match list {
            "actions" => Some(actions),
            "mount_actions" => Some(mount_actions),
            l => match list_row(l) {
                Some(row) => rows.get(row),
                None => command_lanes.iter().find(|c| c.kind.list() == l).map(|c| &c.actions),
            },
        }
    }

    /// A unit's weapon keys of a list of [`WEAPON_LISTS`].
    pub fn weapons(&self, list: &str) -> Option<&Vec<WeaponKey>> {
        let TrackContent::Unit { weapon, command_lanes, .. } = self else { return None };
        match list {
            "weapon" => Some(weapon),
            l => command_lanes.iter().find(|c| c.kind.weapon_list() == l).map(|c| &c.weapon),
        }
    }

    /// [`Self::weapons`], to change.
    pub fn weapons_mut(&mut self, list: &str) -> Option<&mut Vec<WeaponKey>> {
        let TrackContent::Unit { weapon, command_lanes, .. } = self else { return None };
        match list {
            "weapon" => Some(weapon),
            l => command_lanes.iter_mut().find(|c| c.kind.weapon_list() == l).map(|c| &mut c.weapon),
        }
    }

    /// [`Self::sections`], to change; a row lane is made (with the ones before it) when asked for.
    pub fn sections_mut(&mut self, list: &str) -> Option<&mut Vec<ActionKey>> {
        let TrackContent::Unit { actions, mount_actions, rows, command_lanes, .. } = self else { return None };
        match list {
            "actions" => Some(actions),
            "mount_actions" => Some(mount_actions),
            l if CommandKind::of_list(l).is_some() => command_lanes.iter_mut().find(|c| c.kind.list() == l).map(|c| &mut c.actions),
            l => {
                let row = list_row(l)?;
                if rows.len() <= row {
                    rows.resize(row + 1, vec![]);
                }
                rows.get_mut(row)
            }
        }
    }

    /// A unit's track with nothing keyed but its path and sections.
    pub fn unit(unit: u32, path: Vec<PathKey>, actions: Vec<ActionKey>) -> Self {
        TrackContent::Unit {
            unit,
            path,
            actions,
            men: vec![],
            visible: vec![],
            mount: vec![],
            weapon: vec![],
            mount_actions: vec![],
            rows: vec![],
            command_lanes: vec![],
            blood: vec![],
            burn: vec![],
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            TrackContent::Camera(_) => "Camera",
            TrackContent::Cuts { .. } => "Camera Cuts",
            TrackContent::Unit { .. } => "Unit",
            TrackContent::Sound { .. } => "Sound",
            TrackContent::Music { .. } => "Music",
            TrackContent::Subtitles { .. } => "Subtitles",
            TrackContent::Vfx { .. } => "VFX",
            TrackContent::Fade { .. } => "Fade",
            TrackContent::Letterbox { .. } => "Letterbox",
            TrackContent::DepthOfField { .. } => "Depth of field",
            TrackContent::Weather { .. } => "Weather",
        }
    }

    /// Every key's or event's time, sorted (the timeline's marks).
    pub fn times(&self) -> Vec<f64> {
        let mut out: Vec<f64> = match self {
            TrackContent::Camera(rig) => rig.times(),
            TrackContent::Cuts { cuts } => cuts.iter().map(|k| k.t).collect(),
            TrackContent::Unit { path, men, visible, mount, blood, burn, .. } => path
                .iter()
                .map(|k| k.t)
                .chain(SECTION_LISTS.iter().filter_map(|l| self.sections(l)).flatten().map(|k| k.t))
                .chain(WEAPON_LISTS.iter().filter_map(|l| self.weapons(l)).flatten().map(|k| k.t))
                .chain(men.iter().map(|k| k.t))
                .chain(visible.iter().map(|k| k.t))
                .chain(mount.iter().map(|k| k.t))
                .chain(blood.iter().chain(burn).map(|k| k.t))
                .collect(),
            TrackContent::Sound { events } => events.iter().map(|k| k.t).collect(),
            TrackContent::Music { cues } => cues.iter().map(|k| k.t).collect(),
            TrackContent::Subtitles { lines } => lines.iter().map(|k| k.t).collect(),
            TrackContent::Vfx { instances } => instances.iter().map(|k| k.start).collect(),
            TrackContent::Fade { keys } | TrackContent::Letterbox { keys } => keys.iter().map(|k| k.t).collect(),
            TrackContent::DepthOfField { keys } => keys.iter().map(|k| k.t).collect(),
            TrackContent::Weather { keys } => keys.iter().map(|k| k.t).collect(),
        };
        out.sort_by(f64::total_cmp);
        out
    }

    fn sort(&mut self) {
        fn by<T>(v: &mut [T], t: impl Fn(&T) -> f64) {
            v.sort_by(|a, b| t(a).total_cmp(&t(b)));
        }
        match self {
            TrackContent::Camera(rig) => rig.normalize(),
            TrackContent::Cuts { cuts } => by(cuts, |k| k.t),
            TrackContent::Unit { path, actions, men, visible, mount, weapon, mount_actions, rows, command_lanes, blood, burn, .. } => {
                by(path, |k| k.t);
                by(actions, |k| k.t);
                by(weapon, |k| k.t);
                by(mount_actions, |k| k.t);
                rows.iter_mut().for_each(|r| by(r, |k| k.t));
                for lane in command_lanes {
                    by(&mut lane.actions, |k| k.t);
                    by(&mut lane.weapon, |k| k.t);
                }
                by(men, |k| k.t);
                by(visible, |k| k.t);
                by(mount, |k| k.t);
                by(blood, |k| k.t);
                by(burn, |k| k.t);
            }
            TrackContent::Sound { events } => by(events, |k| k.t),
            TrackContent::Music { cues } => by(cues, |k| k.t),
            TrackContent::Subtitles { lines } => by(lines, |k| k.t),
            TrackContent::Vfx { instances } => by(instances, |k| k.start),
            TrackContent::Fade { keys } | TrackContent::Letterbox { keys } => by(keys, |k| k.t),
            TrackContent::DepthOfField { keys } => by(keys, |k| k.t),
            TrackContent::Weather { keys } => by(keys, |k| k.t),
        }
    }
}

/// Format 1's animation keys (each played until the next, `AUTO` giving the unit back to its movement) as sections: each one's
/// length to the next key or the clip's end, the `AUTO` keys dropped (a gap is the movement). Sections with a length are kept.
fn sections_of_format_one(actions: &mut Vec<ActionKey>, clip_end: f64) {
    if actions.iter().all(|a| a.length > 0.0 && a.slot != AUTO_SLOT) {
        return;
    }
    for i in 0..actions.len() {
        if actions[i].length <= 0.0 {
            let next = actions.get(i + 1).map_or(clip_end, |k| k.t);
            actions[i].length = (next - actions[i].t).max(1e-3);
        }
    }
    actions.retain(|a| a.slot != AUTO_SLOT);
}

/// A key usable as a DB key and a folder name: lower case, `_` for anything but letters and digits.
pub fn sanitize_key(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    if s.is_empty() { "wce_battle".into() } else { s }
}

#[cfg(test)]
mod dof_tests {
    use super::*;
    use crate::camera::CameraRig;

    #[test]
    fn an_old_depth_of_field_track_moves_onto_the_cameras() {
        let mut p = Project::new("Test", "attila");
        let key = DofKey { t: 1.0, focus_distance: 30.0, focal_length: 6.0, blur_size: 0.8, interp: Interp::Smooth };
        let track = |id: u32, content: TrackContent| Track { id, name: format!("t{id}"), muted: false, content };
        p.clips.push(Clip {
            id: 1,
            name: "Clip".into(),
            length: 10.0,
            fps: 30,
            tracks: vec![
                track(2, TrackContent::Camera(CameraRig::default())),
                track(3, TrackContent::DepthOfField { keys: vec![key.clone()] }),
            ],
            skippable: true,
            motion_blur: false,
            gore: true,
            burning: true,
        });
        let q = Project::from_json(&p.to_json()).unwrap();
        let tracks = &q.clips.last().unwrap().tracks;
        assert_eq!(tracks.len(), 1);
        let TrackContent::Camera(rig) = &tracks[0].content else { panic!() };
        assert_eq!(rig.dof, vec![key]);
    }
}
