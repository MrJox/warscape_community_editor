//! A skeleton's `.bone_table`: which nodes of its scene are bones, and what each is for. It is in no pack, only beside the skeleton's
//! `.cs2` in a kit. Lines of `name, type, order`, `key=value` lines above them, `//` starts a comment.

/// What a bone is for, which decides what a clip has of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bone {
    /// The body hangs from it: it moves and turns.
    Root,

    /// It hangs from no other bone (a weapon's place): it moves and turns.
    Floating,

    /// Of the body: it turns.
    Core,

    /// The game poses faces and hands itself: a clip has nothing of them unless told.
    Face,
    Hand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub bone: Bone,
    pub order: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoneTable {
    pub version: u32,

    /// Its models have four bones a vertex, not two.
    pub cinematic: bool,
    pub bones: Vec<Line>,
}

impl BoneTable {
    /// # Errors
    ///
    /// A line is none of a bone table's: which one.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut out = Self::default();
        for (number, line) in text.lines().enumerate() {
            let line = line.split("//").next().unwrap_or_default().trim();
            let wrong = |what: &str| format!("line {}: {what}", number + 1);
            if line.is_empty() {
                continue;
            }

            if let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "version" => out.version = value.trim().parse().map_err(|_| wrong("the version is not a number"))?,
                    "cinematic" => out.cinematic = value.trim().eq_ignore_ascii_case("true"),
                    _ => {}
                }

                continue;
            }

            let mut words = line.split(',').map(str::trim);
            let (name, kind) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
            let bone = match kind.to_ascii_uppercase().as_str() {
                "BT_ROOT" => Bone::Root,
                "BT_FLOATING" => Bone::Floating,
                "BT_CORE" => Bone::Core,
                "BT_FACE" => Bone::Face,
                "BT_LEFT_HAND" | "BT_RIGHT_HAND" => Bone::Hand,
                _ => return Err(wrong(&format!("`{kind}` is no type of bone"))),
            };
            let order = words.next().unwrap_or("1").parse().map_err(|_| wrong("the order is not a number"))?;
            if out.bones.iter().any(|b| b.name.eq_ignore_ascii_case(name)) {
                return Err(wrong(&format!("`{name}` is there twice")));
            }

            out.bones.push(Line { name: name.to_owned(), bone, order });
        }

        if out.bones.is_empty() { Err("it has no bones".to_owned()) } else { Ok(out) }
    }

    pub fn bone(&self, name: &str) -> Option<Bone> {
        self.bones.iter().find(|b| b.name.eq_ignore_ascii_case(name)).map(|b| b.bone)
    }
}

/// What a bone without tracks in the game's clips is, by its name.
pub fn still(name: &str) -> Bone {
    let name = name.to_ascii_lowercase();
    let of_hand = ["hand", "finger", "thumb", "index", "middle", "ring", "pinky"].iter().any(|w| name.contains(w));
    if of_hand { Bone::Hand } else { Bone::Face }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_read() {
        let text = "// \"x\" bones definition\r\nversion=2\r\ncinematic=true\r\n\r\n// <bone_name>, <bone_type>\r\nHips,\t\tBT_ROOT,\t0\r\n\
                    arm,\tbt_core,\t1\r\nfinger, BT_LEFT_HAND, 1, flag\r\n";
        let t = BoneTable::parse(text).unwrap();
        assert_eq!((t.version, t.cinematic, t.bones.len()), (2, true, 3));
        assert_eq!((t.bone("hips"), t.bone("Finger"), t.bone("leg")), (Some(Bone::Root), Some(Bone::Hand), None));
        assert!(BoneTable::parse("a, BT_ROOT, 0\nb, BT_WING, 1").unwrap_err().starts_with("line 2: `BT_WING`"));
        assert!(BoneTable::parse("a, BT_ROOT, 0\nA, BT_CORE, 1").unwrap_err().contains("twice"));
        assert!(BoneTable::parse("version=1").is_err());
        assert_eq!((still("bn_leftHandThumb1"), still("bn_jaw")), (Bone::Hand, Bone::Face));
    }
}
