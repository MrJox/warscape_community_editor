//! Battle animation tables, as text: `animations/animation_tables/animation_tables.txt` (a unit's table: its skeletons, mount table and
//! fragments) and `animations/animation_fragments/*.txt` (a fragment: the clips of each slot). rpfm_lib reads the binary forms of later games.
//!
//! A slot can have several lines (the alternatives the game picks among). A fragment line is
//! `SLOT filename = "..." metadata = "..." metadata_sound = "..." flags` (the two metadata optional), the flags separated by commas (`blend_in_time = 0.20`,
//! `weapon_bone_2 = on`, `single_frame_variant = true`), or just a slot and flags (`RIDER_SHIELD_UP cancel,`).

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
}

impl FragmentEntry {
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The weapon bones the line shows, bit `n - 1` for `weapon_bone_n`: from none (a table's `default_equipment_display`, which
    /// vanilla never uses, isn't read), each `weapon_bone_n = on` / `off` in file order setting or clearing its bit (Linux
    /// `BATTLE_ENTITY_ANIMATION_TABLE_FRAGMENT::parse`).
    pub fn equipment_display(&self) -> u8 {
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
    }
}

/// A fragment file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fragment {
    pub skeleton: String,
    pub cinematic: bool,
    pub entries: Vec<FragmentEntry>,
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

    /// Fragment names, in order: `animations/animation_fragments/<name>.txt`.
    pub fragments: Vec<String>,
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
    use super::{parse_fragment, parse_tables, table_text, with_clip};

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
}
