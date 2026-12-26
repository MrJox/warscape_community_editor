//! The events of a clip as people know them: what each kind of a `.meta` or `.snd.meta` entry does ([`crate::anim_meta`]), what its fields
//! are, and a new one with values that work. The names are the engine's own (`UTILITYLIB::META_DATA_*`), the versions and values of a new
//! entry those most of the game's files have.

use crate::anim_meta::{MetaEntry, MetaField, grammar};

/// What a field is, for the control that edits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meaning {
    /// A 0-based row of `audio/sound_animation_triggers.csv`.
    Sound,

    /// One of a fixed list, by its number.
    Choice(&'static [&'static str]),

    /// One of a list of texts; others are allowed.
    Words(&'static [&'static str]),

    /// `true` or `false`.
    Flag,

    /// 0 to 1.
    Weight,
    Seconds,

    /// Of a position or a length.
    Metres,

    /// x, y, z or w of a rotation (a quaternion).
    Turn,

    /// A bone of the skeleton by its number, -1 for none.
    Bone,
    Clip,
    Model,
    Effect,

    /// How many times as large.
    Scale,
    Number,
    Text,
}

/// One value of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub hint: &'static str,
    pub meaning: Meaning,
}

/// The rows of the timeline: what belongs together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Sounds,
    Hands,
    Weapons,
    Combat,
    Effects,
    Clips,
}

impl Group {
    pub const ALL: [Self; 6] = [Self::Sounds, Self::Hands, Self::Weapons, Self::Combat, Self::Effects, Self::Clips];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sounds => "Sounds",
            Self::Hands => "Hands and face",
            Self::Weapons => "Weapons",
            Self::Combat => "Hits and shots",
            Self::Effects => "Effects and props",
            Self::Clips => "Other animations",
        }
    }
}

/// A kind of event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventKind {
    /// As the files have it.
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    pub group: Group,

    /// Of a new one.
    pub version: u32,

    /// It lasts from its start to its end; else it is a moment.
    pub lasts: bool,

    /// With no time of its own (start and end 0) it is there all through the clip; a new one is.
    pub always: bool,

    /// It is kept in the `.snd.meta`; else in the `.meta`.
    pub sound: bool,
}

const fn moment(id: &'static str, name: &'static str, group: Group, version: u32, hint: &'static str) -> EventKind {
    EventKind { id, name, hint, group, version, lasts: false, always: false, sound: false }
}

const fn sound(id: &'static str, name: &'static str, version: u32, hint: &'static str) -> EventKind {
    EventKind { sound: true, ..moment(id, name, Group::Sounds, version, hint) }
}

const fn spell(id: &'static str, name: &'static str, group: Group, version: u32, always: bool, hint: &'static str) -> EventKind {
    EventKind { lasts: true, always, ..moment(id, name, group, version, hint) }
}

const fn state(id: &'static str, name: &'static str, group: Group, version: u32, hint: &'static str) -> EventKind {
    EventKind { always: true, ..moment(id, name, group, version, hint) }
}

/// Every kind the clips of Attila have.
pub const KINDS: [EventKind; 27] = [
    sound("SOUND_TRIGGER", "Sound", 2, "Plays a sound: a footstep, the rustle of clothes, a shout, a weapon"),
    sound("SOUND_IMPACT", "Hit sound", 2, "The sound of a blow in a matched fight: what hits, and what it lands on"),
    sound("SOUND_ATTACK_TYPE", "Attack sound", 3, "What this man hits with at this moment, for the sound of the blow"),
    sound("SOUND_DEFEND_TYPE", "Defend sound", 3, "What this man is hit on at this moment, for the sound of the blow"),
    moment("RHAND_POSE", "Right hand", Group::Hands, 2, "How the fingers of the right hand are held from here on"),
    moment("LHAND_POSE", "Left hand", Group::Hands, 2, "How the fingers of the left hand are held from here on"),
    moment("FACE_POSE", "Face", Group::Hands, 2, "The look of the face from here on"),
    spell("WEAPON_ON", "Weapon shown", Group::Weapons, 3, false, "The weapon is seen only during it"),
    state(
        "WEAPON_RHAND",
        "Weapon in right hand",
        Group::Weapons,
        3,
        "The weapon keeps its place in the right hand, whatever other animations do",
    ),
    state(
        "WEAPON_LHAND",
        "Weapon in left hand",
        Group::Weapons,
        3,
        "The weapon keeps its place in the left hand, whatever other animations do",
    ),
    state("WEAPON_HIP", "Weapon on the hip", Group::Weapons, 3, "The weapon keeps its place on the hip, whatever other animations do"),
    state("DOCK_EQPT_LHAND", "Gear in left hand", Group::Weapons, 3, "The gear is carried in the left hand"),
    state("DOCK_EQPT_BACK", "Gear on the back", Group::Weapons, 3, "The gear is carried on the back"),
    moment("IMPACT_POS", "Blow lands", Group::Combat, 2, "When and where the blow lands: the enemy is hit at this moment"),
    moment("FIRE_POS", "Shot leaves", Group::Combat, 2, "When and where the arrow, stone or spear leaves"),
    moment("TARGET_POS", "Target place", Group::Combat, 2, "Where the target is"),
    state("DISTANCE", "Distance", Group::Combat, 2, "How far away the other one stands"),
    state("WOUNDED_POSE", "Lies as", Group::Combat, 2, "How the man lies or kneels at the end of it"),
    moment("DISMEMBER", "Limb cut off", Group::Combat, 2, "A limb comes off, and flies away"),
    moment(
        "CAMPAIGN_DISMEMBER",
        "Limb cut off (campaign)",
        Group::Combat,
        2,
        "A limb comes off on the campaign map, with an animation of its own",
    ),
    spell("EFFECT", "Effect", Group::Effects, 5, false, "Fire, dust or smoke"),
    spell("BLOOD", "Blood", Group::Effects, 5, false, "Blood sprays, when the game shows it"),
    spell("PROP", "Prop", Group::Effects, 4, true, "A thing that is held or carried"),
    spell(
        "ANIMATED_PROP",
        "Moving prop",
        Group::Effects,
        4,
        true,
        "A thing that is held or carried and has an animation of its own, such as a bow",
    ),
    moment("PULL_ROPE", "Rope pulled", Group::Effects, 2, "The rope of a siege engine is pulled"),
    spell("SPLICE", "Another animation over it", Group::Clips, 4, true, "Parts of the body play another animation"),
    state("FACEFX", "Face animation", Group::Clips, 2, "A face animation with speech"),
];

const HANDS: &[&str] = &["Relaxed", "Loose", "Flat", "Shield", "Spear", "Sword, angled", "Sword, standing", "Sword, straight", "Pointing"];
const WEAPONS: &[&str] = &["None", "Weapon 1", "Weapon 2", "Weapon 3", "Weapon 4", "Weapon 5"];
const ATTACKS: &[&str] = &["Slash", "Stab in", "Stab out", "Haft", "Shield bash", "Punch", "Kick", "Head", "Body"];
const DEFENDS: &[&str] = &["Weapon's edge", "Weapon's haft", "Shield", "Armour", "Body"];
const ATTACHED: &[&str] = &["As the model is made", "By its animation", "At the bone", "To the skeleton"];
const REPLACES: &[&str] = &["The missile", "Weapon 1", "Weapon 2", "Weapon 3", "Weapon 4", "Weapon 5", "Nothing"];
const WOUNDS: &[&str] = &["Dead", "Facedown", "Faceup", "Kneel", "Kneel Alt", "Burn", "Poison"];

const fn field(name: &'static str, meaning: Meaning, hint: &'static str) -> Field {
    Field { name, hint, meaning }
}

const IN: Field = field("Blend in", Meaning::Seconds, "How long before its start it comes in");
const OUT: Field = field("Blend out", Meaning::Seconds, "How long after its end it goes out");
const POSITION: [Field; 3] =
    [field("X", Meaning::Metres, "To the side"), field("Y", Meaning::Metres, "Up"), field("Z", Meaning::Metres, "Along the way he faces")];
const ROTATION: [Field; 4] = [
    field("Turn X", Meaning::Turn, "Its rotation (a quaternion)"),
    field("Turn Y", Meaning::Turn, "Its rotation (a quaternion)"),
    field("Turn Z", Meaning::Turn, "Its rotation (a quaternion)"),
    field("Turn W", Meaning::Turn, "Its rotation (a quaternion)"),
];

/// A kind by the files' name for it.
pub fn kind(id: &str) -> Option<&'static EventKind> {
    KINDS.iter().find(|k| k.id == id)
}

/// What the fields of an entry are, in the file's order; as many as the entry has. Empty for a kind that isn't known.
pub fn fields(kind: &str, version: u32) -> Vec<Field> {
    let Some(types) = grammar(kind, version) else { return vec![] };
    let mut out: Vec<Field> = match kind {
        "SOUND_TRIGGER" => vec![
            field("Sound", Meaning::Sound, "Which sound; what is heard also depends on the ground, his armour and his weapon"),
            field("Bone", Meaning::Bone, "Where it comes from"),
        ],
        "SOUND_IMPACT" => {
            vec![field("Hits with", Meaning::Choice(ATTACKS), "What hits"), field("Lands on", Meaning::Choice(DEFENDS), "What is hit")]
        }
        "SOUND_ATTACK_TYPE" => vec![field("Hits with", Meaning::Choice(ATTACKS), "What hits"), IN, OUT],
        "SOUND_DEFEND_TYPE" => vec![field("Is hit on", Meaning::Choice(DEFENDS), "What is hit"), IN, OUT],
        "RHAND_POSE" | "LHAND_POSE" => vec![
            field("Held as", Meaning::Choice(HANDS), "How the fingers are held"),
            field("Strength", Meaning::Weight, "How much of it is taken"),
        ],
        "FACE_POSE" => {
            vec![field("Face", Meaning::Number, "The number of the face"), field("Strength", Meaning::Weight, "How much of it is taken")]
        }
        "WEAPON_ON" | "WEAPON_RHAND" | "WEAPON_LHAND" | "WEAPON_HIP" | "DOCK_EQPT_LHAND" | "DOCK_EQPT_BACK" => {
            vec![field("Weapon", Meaning::Choice(WEAPONS), "Which of his weapon slots"), IN, OUT]
        }

        "IMPACT_POS" | "FIRE_POS" | "TARGET_POS" => POSITION.to_vec(),
        "DISTANCE" => vec![field("Distance", Meaning::Metres, "Between the two")],
        "WOUNDED_POSE" => vec![field("Lies as", Meaning::Words(WOUNDS), "How he lies or kneels")],
        "DISMEMBER" => {
            let mut all = vec![
                field("Bone", Meaning::Bone, "Where the limb comes off"),
                field("Along the bone", Meaning::Weight, "How far along the bone the cut is"),
            ];
            all.extend(["Flies X", "Flies Y", "Flies Z"].map(|n| field(n, Meaning::Metres, "Which way the limb flies")));
            all.extend(["Spins X", "Spins Y", "Spins Z"].map(|n| field(n, Meaning::Turn, "How the limb spins")));
            all
        }

        "CAMPAIGN_DISMEMBER" => vec![
            field("Bone", Meaning::Bone, "Where the limb comes off"),
            field("Limb's animation", Meaning::Clip, "What the limb does then"),
        ],
        "EFFECT" | "BLOOD" => {
            let mut all = vec![
                field("Effect", Meaning::Effect, "Which effect"),
                field("Moves along", Meaning::Flag, "It stays with the bone; else it stays where it began"),
            ];
            all.extend(POSITION);
            all.extend(ROTATION);
            all.push(field("Bone", Meaning::Bone, "What it is on"));
            all.push(field("Size", Meaning::Scale, "How many times as large as made"));
            all
        }

        "PROP" | "ANIMATED_PROP" => {
            let mut all =
                vec![field("Model", Meaning::Model, "What is held"), field("Its animation", Meaning::Clip, "What the thing itself does")];
            all.extend(POSITION);
            all.extend(ROTATION);
            all.push(field("Bone", Meaning::Bone, "What it is on"));
            all.push(field("Placed", Meaning::Choice(ATTACHED), "How its place on the bone is found"));
            all.push(field("In place of", Meaning::Choice(REPLACES), "What is hidden meanwhile"));
            all
        }

        "SPLICE" => {
            let clip = field("Animation", Meaning::Clip, "What is played over this one");
            let weight = |name, hint| field(name, Meaning::Weight, hint);
            let weights = [
                weight("Torso", "How much the torso follows it"),
                weight("Left arm", "How much the left arm follows it"),
                weight("Right arm", "How much the right arm follows it"),
                weight("Legs", "How much the legs follow it"),
            ];
            let pose = field("Weapon's pose", Meaning::Flag, "The weapons are held as in it");
            if version < 3 {
                [&[clip][..], &weights, &[pose]].concat()
            } else {
                let from = field("Compared to", Meaning::Clip, "An added animation counts from this one's first frame; none: from its own");
                let added = field("Added", Meaning::Flag, "Its movement is added to this one's; else it takes its place");
                let whole =
                    field("Whole length", Meaning::Flag, "It is stretched from the event's start to its end; else over the whole clip");
                [&[clip, from][..], &weights, &[IN, OUT, added, pose, whole]].concat()
            }
        }

        "FACEFX" => vec![
            field("Group", Meaning::Text, "The group it is in"),
            field("Animation", Meaning::Text, "Its name in the group"),
            field("Sound", Meaning::Text, "What is said"),
            field("Strength", Meaning::Weight, "How much of it is taken"),
            IN,
            OUT,
        ],
        _ => vec![],
    };
    while out.len() < types.len() {
        out.push(field("Value", Meaning::Number, "What it does isn't known"));
    }

    out.truncate(types.len());
    out
}

/// A new event at a time of the clip, or without one if it is of a kind that is there all through; `None` for a kind that isn't known.
pub fn new_event(id: &str, time: f32) -> Option<MetaEntry> {
    let k = kind(id)?;
    let types = grammar(id, k.version)?;
    let value = |(f, t): (&Field, char)| match (t, f.meaning) {
        ('s', Meaning::Flag) => MetaField::Str("false".to_owned()),
        ('s', Meaning::Words(words)) => MetaField::Str(words[0].to_owned()),
        ('s', _) => MetaField::Str(String::new()),
        ('f', Meaning::Scale) => MetaField::F32(1.0),
        ('f', Meaning::Turn) if f.name == "Turn W" => MetaField::F32(1.0),
        ('f', Meaning::Weight) if f.name == "Strength" => MetaField::F32(1.0),
        ('f', Meaning::Weight) if f.name == "Along the bone" => MetaField::F32(0.5),
        ('f', _) => MetaField::F32(0.0),
        (_, Meaning::Choice(c)) if c == WEAPONS => MetaField::U32(1),
        (_, Meaning::Choice(c)) if c == REPLACES => MetaField::U32(REPLACES.len() as u32 - 1),
        (_, Meaning::Choice(c)) if c == ATTACHED => MetaField::U32(2),
        _ => MetaField::U32(0),
    };
    let fields = fields(id, k.version).iter().zip(types.chars()).map(value).collect();
    let (start, end) = match (k.always, k.lasts) {
        (true, _) => (0.0, 0.0),
        (false, true) => (time, time + 0.5),
        (false, false) => (time, time),
    };
    Some(MetaEntry { kind: id.to_owned(), version: Some(k.version), start, end, tag: String::new(), fields })
}

/// If an entry has no time of its own: it is there all through the clip.
pub fn always(e: &MetaEntry) -> bool {
    e.start == 0.0 && e.end == 0.0 && kind(&e.kind).is_none_or(|k| k.always || k.lasts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim_meta::Meta;

    #[test]
    fn every_field_of_every_kind_has_a_name() {
        for k in &KINDS {
            for version in 0..=5 {
                let (all, types) = (fields(k.id, version), grammar(k.id, version).unwrap());
                assert_eq!(all.len(), types.len(), "{} {version}", k.id);
                assert!(all.iter().all(|f| f.name != "Value"), "{} {version}", k.id);
                for (f, t) in all.iter().zip(types.chars()) {
                    let fits = match f.meaning {
                        Meaning::Sound | Meaning::Bone | Meaning::Choice(_) | Meaning::Number => t == 'u',
                        Meaning::Weight | Meaning::Seconds | Meaning::Metres | Meaning::Turn | Meaning::Scale => t == 'f',
                        _ => t == 's',
                    };
                    assert!(fits, "{} {version}: {} is {t}", k.id, f.name);
                }
            }
        }
    }

    #[test]
    fn new_events_read_back() {
        let entries: Vec<_> = KINDS.iter().map(|k| new_event(k.id, 1.5).unwrap()).collect();
        let meta = Meta { version: 2, entries };
        assert_eq!(Meta::decode(&meta.encode()), Some(meta.clone()));
        assert!(meta.entries.iter().all(|e| always(e) == kind(&e.kind).unwrap().always));
        assert!(new_event("NO_SUCH", 0.0).is_none());
    }
}
