//! What is wrong with a unit's animation data: what [`crate::unit_animation`] passes over without a word (a fragment, clip or metadata
//! that doesn't load, a hand pose the table hasn't, a clip made for another skeleton), so that a weapon held wrong can be traced to its
//! file.

use std::collections::{BTreeMap, HashMap};

use wce_formats::anim::Animation;
use wce_formats::anim_meta::{Meta, MetaEntry};
use wce_formats::anim_tables::{AnimationTable, FragmentEntry, parse_fragment};

use crate::anim_pose::inverse_binds;
use crate::unit_animation::{HAND_POSES, file_path, hand_side};
use crate::unit_assembly::Reader;
use crate::unit_catalog::UnitCatalog;

/// The slots a problem's text names before it only counts them.
const SLOTS_NAMED: usize = 3;

/// A clip as the check needs it: its skeleton's name and bones.
struct ClipHead {
    skeleton: String,
    bones: Vec<String>,
}

/// A file read once, however many lines name it.
enum File<T> {
    Missing,
    Unreadable,
    Read(T),
}

impl<T> File<T> {
    fn new(bytes: Option<Vec<u8>>, decode: impl FnOnce(&[u8]) -> Option<T>) -> Self {
        match bytes {
            None => Self::Missing,
            Some(b) => decode(&b).map_or(Self::Unreadable, Self::Read),
        }
    }

    /// What is wrong with it, or what it holds.
    fn get(&self) -> Result<&T, &'static str> {
        match self {
            Self::Missing => Err("isn't in the packs"),
            Self::Unreadable => Err("does not read"),
            Self::Read(v) => Ok(v),
        }
    }
}

struct Checker<'a> {
    read: &'a Reader<'a>,
    clips: HashMap<String, File<ClipHead>>,
    metas: HashMap<String, File<Meta>>,

    /// The table has no hand pose at all: one problem, not one a pose.
    no_hands: bool,

    /// What is wrong, by its text, with the slots it is wrong for.
    out: BTreeMap<String, Vec<String>>,
}

impl Checker<'_> {
    fn add(&mut self, text: String, slot: &str) {
        let slots = self.out.entry(text).or_default();
        if !slot.is_empty() && !slots.iter().any(|s| s == slot) {
            slots.push(slot.to_owned());
        }
    }

    /// A clip's head; what is wrong with it is added as `what`'s.
    fn clip(&mut self, what: &str, path: &str, slot: &str) -> Option<&ClipHead> {
        let path = file_path(path);
        if !self.clips.contains_key(&path) {
            let head = |b: &[u8]| Animation::decode(b, 1).map(|a| ClipHead { skeleton: a.skeleton, bones: a.bones });
            let file = File::new((self.read)(&path), head);
            self.clips.insert(path.clone(), file);
        }

        if let Err(wrong) = self.clips[&path].get() {
            self.add(format!("{what}: {path} {wrong}"), slot);
        }

        self.clips[&path].get().ok()
    }

    fn table(&mut self, table: &AnimationTable) {
        let name = &table.skeleton;
        let stem = format!("animations/skeletons/{name}");
        self.clip("skeleton", &format!("{stem}.anim"), "");
        let binds = format!("{stem}.bone_inv_trans_mats");
        if let Err(wrong) = File::new((self.read)(&binds), inverse_binds).get() {
            self.add(format!("skeleton: {binds} {wrong}"), "");
        }

        let mut entries: Vec<FragmentEntry> = vec![];
        for f in &table.fragments {
            let path = format!("animations/animation_fragments/{f}.txt");
            match File::new((self.read)(&path), |b| parse_fragment(&String::from_utf8_lossy(b))).get() {
                Ok(fragment) => entries.extend(fragment.entries.iter().filter(|e| !e.filename.is_empty()).cloned()),
                Err(wrong) => self.add(format!("fragment of table {}: {path} {wrong}", table.name), ""),
            }
        }

        let hands: Vec<bool> = HAND_POSES.iter().map(|h| entries.iter().any(|e| e.slot == *h)).collect();
        self.no_hands = !hands.contains(&true);
        for e in &entries {
            self.line(table, e, &hands);
        }
    }

    /// A fragment's line: its clip and its metadata.
    fn line(&mut self, table: &AnimationTable, e: &FragmentEntry, hands: &[bool]) {
        let Some(head) = self.clip("clip", &e.filename, &e.slot) else { return };
        let fingers = head.bones.iter().any(|b| hand_side(b).is_some());
        let skeleton = head.skeleton.clone();
        if skeleton != table.skeleton {
            // It plays on its own skeleton, when that loads.
            self.clip(
                &format!("clip made for skeleton {skeleton}, not table {}'s {}", table.name, table.skeleton),
                &format!("animations/skeletons/{skeleton}.anim"),
                &e.slot,
            );
        }

        let path = file_path(&e.metadata);
        let mut poses = vec![];
        if !path.is_empty() {
            let file = self.metas.remove(&path).unwrap_or_else(|| File::new((self.read)(&path), Meta::decode));
            match file.get() {
                Ok(meta) => {
                    for m in &meta.entries {
                        self.entry(m, &e.slot);
                        if matches!(m.kind.as_str(), "LHAND_POSE" | "RHAND_POSE") {
                            poses.extend(m.u32(0).map(|n| n as usize));
                        }
                    }
                }

                Err(wrong) => self.add(format!("metadata (hand poses, props, weapons shown): {path} {wrong}"), &e.slot),
            }

            self.metas.insert(path, file);
        }

        for n in poses.into_iter().filter(|_| fingers) {
            match HAND_POSES.get(n) {
                Some(_) if hands[n] => {}
                Some(_) if self.no_hands => {
                    self.add(format!("hand poses: table {} has no HAND_POSE slot, the fingers stay the skeleton's", table.name), &e.slot);
                }

                Some(pose) => self.add(format!("hand pose {pose}: table {} has no such slot", table.name), &e.slot),
                None => self.add(format!("hand pose {n}: the game has 0 to {}", HAND_POSES.len() - 1), &e.slot),
            }
        }
    }

    /// The files a metadata entry names: a prop's model and clip, a splice's clips.
    fn entry(&mut self, m: &MetaEntry, slot: &str) {
        let named = |i: usize| m.str(i).filter(|p| !p.is_empty());
        match m.kind.as_str() {
            "PROP" | "ANIMATED_PROP" => {
                if let Some(model) = named(0).map(file_path)
                    && (self.read)(&model).is_none()
                {
                    self.add(format!("prop: {model} isn't in the packs"), slot);
                }

                if let Some(clip) = named(1) {
                    self.clip("prop's clip", clip, slot);
                }
            }

            "SPLICE" => {
                if let Some(clip) = named(0) {
                    self.clip("splice", clip, slot);
                }

                // From version 3 a reference clip, used by an additive splice.
                if m.version.unwrap_or(0) >= 3
                    && m.str(8) == Some("true")
                    && let Some(reference) = named(1)
                {
                    self.clip("splice's reference", reference, slot);
                }
            }

            _ => {}
        }
    }
}

/// What is wrong with an animation table's files, a line each with the slots it is wrong for.
pub fn table_problems(read: &Reader, table: &AnimationTable) -> Vec<String> {
    let mut c = Checker { read, clips: HashMap::new(), metas: HashMap::new(), no_hands: false, out: BTreeMap::new() };
    c.table(table);
    c.out
        .into_iter()
        .map(|(text, slots)| {
            let named = slots.iter().take(SLOTS_NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
            match slots.len() {
                0 => text,
                n if n > SLOTS_NAMED => format!("{text} ({named} and {} more)", n - SLOTS_NAMED),
                _ => format!("{text} ({named})"),
            }
        })
        .collect()
}

/// What is wrong with the animations of a unit's soldiers, then of their mounts.
pub fn unit_problems(read: &Reader, catalog: &UnitCatalog, unit: &str) -> Vec<String> {
    let Some(land) = catalog.land_units.get(unit) else { return vec![] };
    // Three Kingdoms' units are made up of men, with tables of their own format: not checked yet.
    if !land.men.is_empty() {
        return vec![];
    }
    let mount = catalog.mounts.get(&land.mount).map(|m| m.animation.as_str());
    std::iter::once(land.man_animation.as_str())
        .chain(mount)
        .flat_map(|name| match catalog.tables.get(name) {
            Some(table) => table_problems(read, table),
            None => vec![format!("animation table {name}: no file of animations/animation_tables has it")],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use wce_formats::anim_tables::AnimationTable;

    use super::table_problems;

    /// A one-bone clip of `skeleton`, version 4 (frames of plain transforms).
    fn clip(skeleton: &str, bone: &str) -> Vec<u8> {
        let mut b = vec![];
        let wide = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u16).to_le_bytes());
            s.encode_utf16().for_each(|c| b.extend(c.to_le_bytes()));
        };
        b.extend(4u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(20f32.to_le_bytes());
        wide(&mut b, skeleton);
        b.extend(0f32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        wide(&mut b, bone);
        b.extend((-1i32).to_le_bytes());
        b.extend([0u8; 16]);
        b.extend(1u32.to_le_bytes());
        [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b
    }

    /// A metadata file of one left hand pose.
    fn hand(pose: u32) -> Vec<u8> {
        let mut b = vec![];
        b.extend(2u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(10u16.to_le_bytes());
        b.extend(b"LHAND_POSE");
        b.extend(1u32.to_le_bytes());
        [0f32, 0.0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(pose.to_le_bytes());
        b.extend(1f32.to_le_bytes());
        b
    }

    #[test]
    fn what_does_not_load_is_told_with_its_slots() {
        let fragment = "version 1\nskeleton_type man\n\
            STAND filename = \"/a.anim\" metadata = \"hand.meta\"\n\
            WALK_1 filename = \"gone.anim\" metadata = \"\"\n\
            RUN_1 filename = \"gone.anim\" metadata = \"\"\n\
            FIRE filename = \"other.anim\" metadata = \"bad.meta\"\n\
            HAND_POSE_RELAX filename = \"a.anim\" metadata = \"\"\n";
        let files: HashMap<&str, Vec<u8>> = HashMap::from([
            ("animations/skeletons/man.anim", clip("man", "bn_lefthandindex1")),
            ("animations/animation_fragments/f.txt", fragment.into()),
            ("a.anim", clip("man", "bn_lefthandindex1")),
            ("other.anim", clip("horse", "bn_hips")),
            ("hand.meta", hand(3)),
            ("bad.meta", vec![1; 12]),
        ]);
        let read = |p: &str| files.get(p).cloned();
        let table = AnimationTable {
            name: "t".into(),
            skeleton: "man".into(),
            fragments: vec!["f".into(), "lost".into()],
            ..AnimationTable::default()
        };
        assert_eq!(
            table_problems(&read, &table),
            [
                "clip made for skeleton horse, not table t's man: animations/skeletons/horse.anim isn't in the packs (FIRE)",
                "clip: gone.anim isn't in the packs (WALK_1, RUN_1)",
                "fragment of table t: animations/animation_fragments/lost.txt isn't in the packs",
                "hand pose HAND_POSE_SHIELD: table t has no such slot (STAND)",
                "metadata (hand poses, props, weapons shown): bad.meta does not read (FIRE)",
                "skeleton: animations/skeletons/man.bone_inv_trans_mats isn't in the packs",
            ]
        );
    }
}
