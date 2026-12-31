//! Battle animation tables, as text: `animations/animation_tables/animation_tables.txt` (a unit's table: its skeletons, mount table and
//! fragments) and `animations/animation_fragments/*.txt` (a fragment: the clips of each slot). rpfm_lib reads the binary forms of later games.
//!
//! A slot can have several lines (the alternatives the game picks among). A fragment line is
//! `SLOT filename = "..." metadata = "..." metadata_sound = "..." flags` (the two metadata optional), the flags separated by commas (`blend_in_time = 0.20`,
//! `weapon_bone_2 = on`, `single_frame_variant = true`), or just a slot and flags (`RIDER_SHIELD_UP cancel,`).
//!
//! Three Kingdoms has both as JSON, one file per table, read into the same types.

use std::collections::HashMap;

use serde_json::Value;

/// A clip of a slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FragmentEntry {
    pub slot: String,

    /// Empty on a line with flags only.
    pub filename: String,
    pub metadata: String,
    pub metadata_sound: String,

    /// Name and value, in file order; the value is empty for a bare flag.
    pub flags: Vec<(String, String)>,

    /// Three Kingdoms' `EquipmentDisplay`, in the place of `weapon_bone_n` flags.
    pub equipment: Option<u8>,
}

impl FragmentEntry {
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The weapon bones the line shows, bit `n - 1` for `weapon_bone_n`: Three Kingdoms' mask as it is; else from none (a table's
    /// `default_equipment_display`, which vanilla never uses, isn't read), each `weapon_bone_n = on` / `off` in file order setting or
    /// clearing its bit (Linux `BATTLE_ENTITY_ANIMATION_TABLE_FRAGMENT::parse`).
    pub fn equipment_display(&self) -> u8 {
        let of_flags = || {
            self.flags.iter().fold(0, |mask, (name, value)| {
                let bit = match name.strip_prefix("weapon_bone_").and_then(|n| n.parse::<u8>().ok()) {
                    Some(n @ 1..=5) => 1 << (n - 1),
                    _ => return mask,
                };
                match value.as_str() {
                    "on" => mask | bit,
                    "off" => mask & !bit,
                    _ => mask,
                }
            })
        };
        self.equipment.unwrap_or_else(of_flags)
    }
}

/// A fragment file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fragment {
    pub skeleton: String,
    pub cinematic: bool,
    pub entries: Vec<FragmentEntry>,

    /// The slots it takes from the fragments before it without a clip of its own (Three Kingdoms' `Disable`).
    pub disabled: Vec<String>,
}

/// What a Three Kingdoms table lists.
#[derive(Clone, Debug, PartialEq)]
pub enum TableEntry {
    Fragment(String),

    /// Another table, whose entries stand here.
    Table(String),
}

/// An `animation_table`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationTable {
    pub name: String,
    pub skeleton: String,

    /// The fuller skeleton of its cinematics (`rome_man`).
    pub skeleton_cinematic: Option<String>,

    /// A rider's: the mount's table.
    pub mount_table: Option<String>,

    /// Fragment names, in order: `animations/animation_fragments/<name>.txt`. Three Kingdoms': its own, and after [`include_tables`]
    /// those of the tables it lists too.
    pub fragments: Vec<String>,

    /// Three Kingdoms: what it lists, in order. Empty for the other games.
    pub entries: Vec<TableEntry>,

    /// Three Kingdoms, a rider's: his table on foot, dismounted or in a unit without mounts.
    pub on_foot_table: Option<String>,

    /// It is Three Kingdoms': its weapons are the slots `weapon_1` to `weapon_6` and its fragments count in the order they are listed.
    pub three_kingdoms: bool,
}

/// Puts the fragments of the tables that Three Kingdoms' tables list in their place, at any depth: a later fragment's slot then wins over
/// an earlier one's as in the game's compiled tables. A table that isn't there, or that would come back to itself, adds nothing.
pub fn include_tables(tables: &mut HashMap<String, AnimationTable>) {
    fn collect<'a>(tables: &'a HashMap<String, AnimationTable>, name: &'a str, within: &mut Vec<&'a str>, out: &mut Vec<String>) {
        let Some(table) = tables.get(name).filter(|_| !within.contains(&name)) else { return };
        within.push(name);
        for entry in &table.entries {
            match entry {
                TableEntry::Fragment(f) => out.push(f.clone()),
                TableEntry::Table(t) => collect(tables, t, within, out),
            }
        }

        within.pop();
    }

    let whole: Vec<(String, Vec<String>)> = tables
        .iter()
        .filter(|(_, t)| t.entries.iter().any(|e| matches!(e, TableEntry::Table(_))))
        .map(|(name, _)| {
            let mut fragments = vec![];
            collect(tables, name, &mut vec![], &mut fragments);
            (name.clone(), fragments)
        })
        .collect();
    for (name, fragments) in whole {
        if let Some(table) = tables.get_mut(&name) {
            table.fragments = fragments;
        }
    }
}

/// `key = "value"` at the start of `s`: the value and what follows.
fn quoted<'a>(s: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
    let s = s.trim_start().strip_prefix(key)?.trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
    s.split_once('"')
}

fn flags(s: &str) -> Vec<(String, String)> {
    s.split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(|f| match f.split_once('=') {
            Some((n, v)) => (n.trim().to_owned(), v.trim().to_owned()),
            None => (f.to_owned(), String::new()),
        })
        .collect()
}

fn fragment_line(slot: &str, rest: &str) -> Option<FragmentEntry> {
    if !rest.trim_start().starts_with("filename") {
        return Some(FragmentEntry { slot: slot.to_owned(), flags: flags(rest), ..FragmentEntry::default() });
    }

    let (filename, rest) = quoted(rest, "filename")?;
    let (metadata, rest) = quoted(rest, "metadata").unwrap_or(("", rest));
    let (metadata_sound, rest) = quoted(rest, "metadata_sound").unwrap_or(("", rest));
    Some(FragmentEntry {
        slot: slot.to_owned(),
        filename: filename.to_owned(),
        metadata: metadata.to_owned(),
        metadata_sound: metadata_sound.to_owned(),
        flags: flags(rest),
        equipment: None,
    })
}

/// Parses a fragment; `None` when a line isn't one.
pub fn parse_fragment(text: &str) -> Option<Fragment> {
    let mut out = Fragment::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match first {
            "version" => {}
            "skeleton_type" => rest.trim().clone_into(&mut out.skeleton),
            "cinematic" => out.cinematic = rest.trim() == "true",
            _ => out.entries.push(fragment_line(first, rest)?),
        }
    }

    Some(out)
}

/// Parses `animation_tables.txt`; `None` when a word isn't where one belongs.
pub fn parse_tables(text: &str) -> Option<Vec<AnimationTable>> {
    let mut words = text.split_whitespace();
    let mut out = vec![];
    while let Some(word) = words.next() {
        match word {
            "version" => {
                words.next()?;
            }

            "animation_table" => {
                let mut table = AnimationTable { name: words.next()?.to_owned(), ..AnimationTable::default() };
                if words.next()? != "{" {
                    return None;
                }

                loop {
                    match words.next()? {
                        "}" => break,
                        "skeleton_type" => words.next()?.clone_into(&mut table.skeleton),
                        "skeleton_type_cinematic" => table.skeleton_cinematic = Some(words.next()?.to_owned()),
                        "mount_table" => table.mount_table = Some(words.next()?.to_owned()),
                        "fragment" => table.fragments.push(words.next()?.to_owned()),
                        _ => return None,
                    }
                }

                out.push(table);
            }

            _ => return None,
        }
    }

    Some(out)
}

/// A fragment's text with one clip for a slot, in the place of all it has there; the other lines stay as they are. The line keeps the flags
/// of the slot's first, or of its first that is no `single_frame_variant`: `new` is shown that one, and gives the clip, its metadata and its
/// sounds. `None` when the slot has no clip.
pub fn with_clip(text: &str, slot: &str, new: impl FnOnce(&FragmentEntry) -> [String; 3]) -> Option<String> {
    let of_slot = |line: &str| {
        let (first, rest) = line.trim().split_once(char::is_whitespace)?;
        fragment_line(first, rest).filter(|e| e.slot == slot && !e.filename.is_empty())
    };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let first = lines.iter().position(|l| of_slot(l).is_some())?;
    let plain = lines.iter().position(|l| of_slot(l).is_some_and(|e| e.flag("single_frame_variant").is_none()));
    let kept = lines[plain.unwrap_or(first)];
    let [filename, metadata, metadata_sound] = new(&of_slot(kept)?);
    let mut out = String::with_capacity(text.len());
    for (i, line) in lines.iter().enumerate() {
        if i == first {
            // The flags are what follows the last quoted value.
            let flags = kept.rsplit_once('"').map_or("", |(_, rest)| rest.trim());
            let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
            out += &format!(
                "{slot}\t\t\t\tfilename = \"{filename}\"\t\tmetadata = \"{metadata}\"\t\tmetadata_sound = \"{metadata_sound}\"\t\t{flags} {end}"
            );
        } else if of_slot(line).is_none() {
            out += line;
        }
    }

    Some(out)
}

/// A fragment's text where the lines of a clip that are `meant` name these files of its events (`metadata`, `metadata_sound`); all else
/// stays as it is. `None` when they do already, or there is no such line.
pub fn with_events(text: &str, clip: &str, files: &[String; 2], meant: impl Fn(&FragmentEntry) -> bool) -> Option<String> {
    let same = |a: &str| a.replace('\\', "/").trim_start_matches('/').eq_ignore_ascii_case(clip);
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let own = line
            .trim()
            .split_once(char::is_whitespace)
            .and_then(|(slot, rest)| fragment_line(slot, rest))
            .filter(|e| same(&e.filename) && meant(e));
        let Some(own) = own.filter(|e| e.metadata != files[0] || e.metadata_sound != files[1]) else {
            out += line;
            continue;
        };

        // The flags are what follows the last quoted value.
        let (head, flags) = line.rsplit_once('"').unwrap_or((line, ""));
        let head = &head[..head.find("filename").unwrap_or(0)];
        let [metadata, sounds] = files;
        out += &format!("{head}filename = \"{}\"\t\tmetadata = \"{metadata}\"\t\tmetadata_sound = \"{sounds}\"{flags}", own.filename);
        changed = true;
    }

    changed.then_some(out)
}

/// The string `key` of a JSON object; empty when it has none.
fn string(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Parses a Three Kingdoms table (`animations/database/battle/tables/<name>.txt`): its `Properties` (`TableName`, `SkeletonName`,
/// `MountTableName`, `UnMountTableName`) and its `Entries`, in order: of `Type` `Fragment`, whose `Value` names
/// `animations/database/battle/fragments/<name>.txt`, or of `Type` `Table`, which names another table ([`include_tables`]). An entry whose
/// `Export` is false is left out, as in the game's compiled table. `None` when it isn't one.
pub fn parse_table_three_kingdoms(text: &str) -> Option<AnimationTable> {
    let v: Value = serde_json::from_str(text).ok()?;
    let properties = v.get("Properties")?;
    let entries: Vec<TableEntry> = v
        .get("Entries")?
        .as_array()?
        .iter()
        .filter(|e| e.get("Export").and_then(Value::as_bool) != Some(false))
        .filter_map(|e| match string(e, "Type").as_str() {
            "Fragment" => Some(TableEntry::Fragment(string(e, "Value"))),
            "Table" => Some(TableEntry::Table(string(e, "Value"))),
            _ => None,
        })
        .collect();
    let own = entries.iter().filter_map(|e| if let TableEntry::Fragment(f) = e { Some(f.clone()) } else { None });
    Some(AnimationTable {
        name: string(properties, "TableName"),
        skeleton: string(properties, "SkeletonName"),
        skeleton_cinematic: None,
        mount_table: Some(string(properties, "MountTableName")).filter(|m| !m.is_empty()),
        fragments: own.collect(),
        entries,
        on_foot_table: Some(string(properties, "UnMountTableName")).filter(|m| !m.is_empty()),
        three_kingdoms: true,
    })
}

/// Parses a Three Kingdoms fragment (`animations/database/battle/fragments/<name>.txt`): per slot of `SlotData` its `Config`
/// (`BlendInTime`, `SelectionWeight`, `SingleFrameVariant`: Attila's flags of these names; `EquipmentDisplay`: the weapons it shows, a
/// bit each) and its `Entries` (`#1`, `#2`...: the clip `animation`, and `metadata`, the clip's and its sound's). A slot with `Disable`
/// set has no clip, whatever an earlier fragment gives it; one with `Ignore` set and not disabled is as if it weren't there. So the
/// game's compiled tables have them. The slots are in the order of their names, as in the game's files. `None` when it isn't one.
pub fn parse_fragment_three_kingdoms(text: &str) -> Option<Fragment> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut out = Fragment { skeleton: string(v.get("Properties")?, "SkeletonName"), ..Fragment::default() };
    for (slot, data) in v.get("SlotData")?.as_object()? {
        let config = |key: &str| data.get("Config").and_then(|c| c.get(key));
        let is_set = |key: &str| config(key).and_then(Value::as_bool) == Some(true);
        if is_set("Disable") {
            out.disabled.push(slot.clone());
            continue;
        }

        let Some(entries) = data.get("Entries").and_then(Value::as_object).filter(|_| !is_set("Ignore")) else { continue };
        let equipment = config("EquipmentDisplay").and_then(Value::as_u64).map(|mask| mask as u8);

        let mut flags = vec![];
        for (key, flag) in [("BlendInTime", "blend_in_time"), ("SelectionWeight", "selection_weight")] {
            flags.extend(config(key).and_then(Value::as_f64).map(|v| (flag.to_owned(), v.to_string())));
        }

        if is_set("SingleFrameVariant") {
            flags.push(("single_frame_variant".to_owned(), "true".to_owned()));
        }

        let mut entries: Vec<(&String, &Value)> = entries.iter().collect();
        entries.sort_by_key(|(k, _)| k.trim_start_matches('#').parse::<u32>().unwrap_or(u32::MAX));
        for (_, e) in entries {
            let metadata = |i: usize| e.get("metadata").and_then(|m| m.get(i)).and_then(Value::as_str).unwrap_or_default().to_owned();
            out.entries.push(FragmentEntry {
                slot: slot.clone(),
                filename: string(e, "animation"),
                metadata: metadata(0),
                metadata_sound: metadata(1),
                flags: flags.clone(),
                equipment,
            });
        }
    }

    Some(out)
}

/// The text of a file with one table: this one.
pub fn table_text(table: &AnimationTable) -> String {
    let mut out = format!("version 1\r\n\r\nanimation_table {}\r\n{{\r\n\t\tskeleton_type\t\t{}\r\n", table.name, table.skeleton);
    let more = [("skeleton_type_cinematic", &table.skeleton_cinematic), ("mount_table", &table.mount_table)];
    for (key, value) in more.into_iter().filter_map(|(k, v)| Some((k, v.as_ref()?))) {
        out += &format!("\t\t{key}\t\t{value}\r\n");
    }

    out += "\r\n";
    table.fragments.iter().for_each(|f| out += &format!("\t\tfragment\t\t{f}\r\n"));
    out + "}\r\n"
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        TableEntry, include_tables, parse_fragment, parse_fragment_three_kingdoms, parse_table_three_kingdoms, parse_tables, table_text,
        with_clip, with_events,
    };

    #[test]
    fn a_clip_takes_the_place_of_a_slots_others() {
        let text = "version 1\r\n\r\nskeleton_type\t\tman\r\n\r\nWALK_1\t\tfilename = \"w.anim\"\t\tx = on, \r\nSTAND\t\tfilename = \"a.anim\"\t\tmetadata = \"a.meta\"\t\tsingle_frame_variant = true, \r\nSTAND\t\tfilename = \"b.anim\"\t\tmetadata = \"\"\t\tmetadata_sound = \"\"\t\tblend_in_time = 0.20, weapon_bone_2 = on, \r\nSTAND_IDLE_1\t\tfilename = \"i.anim\"\t\t\r\nSTAND cancel, \r\n";
        let new = with_clip(text, "STAND", |old| [format!("n{}", old.filename), String::new(), "n.snd.meta".to_owned()])
            .expect("it has the slot");
        let (old, f) = (parse_fragment(text).expect("parses"), parse_fragment(&new).expect("parses"));
        let stand: Vec<_> = f.entries.iter().filter(|e| e.slot == "STAND").collect();
        assert_eq!((stand.len(), stand[0].filename.as_str(), stand[0].metadata_sound.as_str()), (2, "nb.anim", "n.snd.meta"));
        assert_eq!((stand[0].flag("blend_in_time"), stand[0].flag("weapon_bone_2"), stand[0].flags.len()), (Some("0.20"), Some("on"), 2));
        assert_eq!((&f.entries[0], &f.entries[2]), (&old.entries[0], &old.entries[3]));
        let others = |t: &str| t.split_inclusive('\n').filter(|l| !l.starts_with("STAND\t")).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(others(text), others(&new), "the other lines are as they were");
        assert!(with_clip(text, "RUN_1", |_| Default::default()).is_none());
    }

    #[test]
    fn the_lines_of_a_clip_name_its_events() {
        let text = "version 1\r\nWALK_1\t\tfilename = \"\\Animations\\w.anim\"\t\tx = on, \r\nRUN_1\t\tfilename = \"r.anim\"\t\tmetadata = \"r.meta\"\t\t\r\nWALK_2 filename = \"animations/w.anim\" metadata = \"old\" metadata_sound = \"\" y = 1, \r\n";
        let files = ["animations/w.meta", "animations/w.snd.meta"].map(str::to_owned);
        let new = with_events(text, "animations/w.anim", &files, |_| true).expect("two lines have it");
        let (old, f) = (parse_fragment(text).expect("parses"), parse_fragment(&new).expect("parses"));
        for k in [0, 2] {
            let e = &f.entries[k];
            assert_eq!([&e.metadata, &e.metadata_sound], [&files[0], &files[1]]);
            assert_eq!((&e.slot, &e.filename, &e.flags), (&old.entries[k].slot, &old.entries[k].filename, &old.entries[k].flags));
        }

        assert!(new.contains(text.split_inclusive('\n').nth(2).expect("a line")), "the other line is as it was");
        assert_eq!(with_events(&new, "animations/w.anim", &files, |_| true), None, "they do already");
        assert_eq!(with_events(text, "animations/x.anim", &files, |_| true), None);
        let new = with_events(text, "animations/w.anim", &files, |e| e.metadata == "old").expect("one line has these");
        assert_eq!(parse_fragment(&new).expect("parses").entries[0], old.entries[0], "the clip's other line keeps its own");
    }

    #[test]
    fn a_table_is_read_as_written() {
        let t = parse_tables("animation_table a\n{\nskeleton_type s\nskeleton_type_cinematic c\nmount_table m\nfragment f\nfragment g\n}\nanimation_table b { skeleton_type s }").expect("parses");
        for table in t {
            assert_eq!(parse_tables(&table_text(&table)), Some(vec![table]));
        }
    }

    #[test]
    fn reads_a_fragment() {
        let f = parse_fragment("version 1\r\n\r\nskeleton_type\t\tboar\r\ncinematic\t\tfalse\r\n\r\nSTAND\t\t\t\tfilename = \"a.anim\"\t\tmetadata = \"\"\t\tmetadata_sound = \"a.snd.meta\"\t\tblend_in_time = 0.20, weapon_bone_2 = on, \r\nRIDER_SHIELD_UP\t\t\t\tcancel, \r\n").expect("parses");
        assert_eq!((f.skeleton.as_str(), f.cinematic, f.entries.len()), ("boar", false, 2));
        let e = &f.entries[0];
        assert_eq!(
            (e.slot.as_str(), e.filename.as_str(), e.metadata.as_str(), e.metadata_sound.as_str()),
            ("STAND", "a.anim", "", "a.snd.meta")
        );
        assert_eq!((e.flag("blend_in_time"), e.flag("weapon_bone_2"), e.flag("other")), (Some("0.20"), Some("on"), None));
        assert_eq!((f.entries[1].filename.as_str(), f.entries[1].flag("cancel")), ("", Some("")));
        assert_eq!((e.equipment_display(), f.entries[1].equipment_display()), (0b10, 0));
        let f = parse_fragment(
            "STAND filename = \"a.anim\" weapon_bone_1 = on, weapon_bone_5 = on, weapon_bone_1 = off, weapon_bone_6 = on,\n",
        )
        .expect("parses");
        assert_eq!(f.entries[0].equipment_display(), 0b1_0000);
        let f = parse_fragment("STAND\t\tfilename = \"a.anim\"\t\tmetadata = \"a.meta\"    blend_in_time = 0.10,\n").expect("parses");
        assert_eq!(
            (f.entries[0].metadata.as_str(), f.entries[0].metadata_sound.as_str(), f.entries[0].flag("blend_in_time")),
            ("a.meta", "", Some("0.10"))
        );
    }

    #[test]
    fn reads_the_tables() {
        let t = parse_tables("version 1\n\nanimation_table rider\n{\n\tskeleton_type\t\trome_man_game\n\tskeleton_type_cinematic\t\trome_man\n\tmount_table\t\tmount\n\n\tfragment\t\ta\n\tfragment\t\tb\n}\n\nanimation_table mount\n{\n\tskeleton_type\t\thorse_r2\n}\n").expect("parses");
        assert_eq!(t.len(), 2);
        assert_eq!(
            (t[0].skeleton_cinematic.as_deref(), t[0].mount_table.as_deref(), t[0].fragments.len()),
            (Some("rome_man"), Some("mount"), 2)
        );
        assert_eq!((t[1].name.as_str(), t[1].skeleton.as_str(), t[1].mount_table.as_deref()), ("mount", "horse_r2", None));
        assert!(parse_tables("animation_table a\n{\n\tother x\n}\n").is_none());
    }

    #[test]
    fn reads_a_three_kingdoms_table() {
        let t = parse_table_three_kingdoms(
            r#"{"Entries": [{"Export": true, "Type": "Table", "Value": "x"}, {"Export": true, "Type": "Fragment", "Value": "a"},
                {"Export": false, "Type": "Table", "Value": "base"}],
            "Properties": {"MountTableName": "horse", "UnMountTableName": "man", "SkeletonName": "male01", "TableName": "t"}, "Version": 2}"#,
        )
        .expect("parses");
        assert_eq!((t.name.as_str(), t.skeleton.as_str(), t.mount_table.as_deref()), ("t", "male01", Some("horse")));
        assert_eq!((t.on_foot_table.as_deref(), t.three_kingdoms), (Some("man"), true));
        assert_eq!(t.fragments, ["a"]);
        assert_eq!(t.entries, [TableEntry::Table("x".to_owned()), TableEntry::Fragment("a".to_owned())]);
        let t = parse_table_three_kingdoms(r#"{"Entries": [], "Properties": {"MountTableName": ""}}"#).expect("parses");
        assert_eq!(t.mount_table, None);
        for text in ["", "version 1", "[]", r#"{"Entries": []}"#, r#"{"Properties": {}, "Entries": {}}"#] {
            assert!(parse_table_three_kingdoms(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_table_takes_the_fragments_of_the_tables_it_lists() {
        let table = |name: &str, entries: &[(&str, &str)]| {
            let entries: Vec<String> = entries.iter().map(|(t, v)| format!(r#"{{"Type": "{t}", "Value": "{v}"}}"#)).collect();
            let text = format!(r#"{{"Entries": [{}], "Properties": {{"TableName": "{name}"}}}}"#, entries.join(","));
            (name.to_owned(), parse_table_three_kingdoms(&text).expect("parses"))
        };
        let mut tables = HashMap::from([
            table("base", &[("Fragment", "a"), ("Fragment", "b")]),
            table("bow", &[("Table", "base"), ("Fragment", "c")]),
            table("hero", &[("Fragment", "d"), ("Table", "bow"), ("Table", "gone"), ("Fragment", "e")]),
            table("round", &[("Fragment", "f"), ("Table", "trip")]),
            table("trip", &[("Table", "round"), ("Fragment", "g")]),
        ]);
        include_tables(&mut tables);
        let of = |name: &str| tables[name].fragments.join(" ");
        assert_eq!([of("base"), of("bow"), of("hero"), of("round"), of("trip")], ["a b", "a b c", "d a b c e", "f g", "f g"]);
    }

    #[test]
    fn reads_a_three_kingdoms_fragment() {
        let f = parse_fragment_three_kingdoms(
            r##"{"Properties": {"SkeletonName": "male01"}, "SlotData": {
            "DEATH": {"Config": {"Ignore": true}, "Entries": {"#1": {"animation": "ignored.anim", "metadata": ["", ""]}}},
            "RUN": {"Config": {"Disable": true, "Ignore": true}, "Entries": {"#1": {"animation": "off.anim", "metadata": ["", ""]}}},
            "STAND": {"Config": {"BlendInTime": 0.25, "SelectionWeight": 1, "SingleFrameVariant": true, "Disable": false, "EquipmentDisplay": 47},
                "Entries": {"#10": {"animation": "c.anim"}, "#2": {"animation": "b.anim", "metadata": ["", ""]},
                    "#1": {"animation": "a.anim", "metadata": ["a.anm.meta", "a.snd.meta"]}}},
            "WALK": {"Config": {}, "Entries": {}}}}"##,
        )
        .expect("parses");
        assert_eq!((f.skeleton.as_str(), f.disabled), ("male01", vec!["RUN".to_owned()]));
        assert_eq!(f.entries.iter().map(|e| e.filename.as_str()).collect::<Vec<_>>(), ["a.anim", "b.anim", "c.anim"]);
        let e = &f.entries[0];
        assert_eq!((e.slot.as_str(), e.metadata.as_str(), e.metadata_sound.as_str()), ("STAND", "a.anm.meta", "a.snd.meta"));
        assert_eq!(
            (e.flag("blend_in_time"), e.flag("selection_weight"), e.flag("single_frame_variant")),
            (Some("0.25"), Some("1"), Some("true"))
        );
        assert_eq!(e.equipment_display(), 0b10_1111, "all but the fifth weapon");
        for text in ["", "version 1", "[]", r#"{"SlotData": {}}"#, r#"{"Properties": {}, "SlotData": []}"#] {
            assert!(parse_fragment_three_kingdoms(text).is_none(), "{text}");
        }
    }
}
