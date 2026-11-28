//! The game's matched combat (`animations/matched_combat/attila_generated.txt`): pairs of clips made for two men in one space, an
//! attacker's (alliance 0) and a defender's (alliance 1), each from a state to a state (`combat_ready`, `attack_a`.., `defend_1`..,
//! `dead`, `standing`). A pair's two clips play together, as sections of two units; a man's end state is the next pair's start.

/// The file the game reads its pairs from.
pub const MATCHED_COMBAT_FILE: &str = "animations/matched_combat/attila_generated.txt";

/// One side of a pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchedClip {
    /// The man's clip (a mount's, for a rider), and the rider's when he rides.
    pub file: String,
    pub rider: String,
    pub start: String,
    pub end: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchedPair {
    /// What the men hold (`sword_shield`, `spear_shield`, `falx`...).
    pub equipment: String,
    pub attacker: MatchedClip,
    pub defender: MatchedClip,
}

impl MatchedPair {
    /// Men on foot (no rider's clips, no animals'): the pairs a unit's soldiers or characters play.
    pub fn on_foot(&self) -> bool {
        self.attacker.rider.is_empty() && self.defender.rider.is_empty() && self.attacker.file.contains("/human/")
    }

    /// The folder its clips are in: `into`, `attack`, `defend`, `counter`, `kill`, `formation`...
    pub fn kind(&self) -> &str {
        let mut parts = self.attacker.file.rsplit('/');
        parts.next();
        parts.next().unwrap_or("")
    }

    /// How a picker names it: what they hold, the kind, each man's states.
    pub fn label(&self) -> String {
        let state = |c: &MatchedClip| format!("{} > {}", c.start, c.end);
        format!(
            "{} {}: attacker {}, defender {}  ({})",
            self.equipment.trim_end_matches('_').replace('_', " and "),
            self.kind(),
            state(&self.attacker),
            state(&self.defender),
            self.attacker.file.rsplit('/').next().unwrap_or("").trim_end_matches(".anim")
        )
    }
}

/// The pairs of the file's text (pairs of other than two clips are left out).
pub fn parse(text: &str) -> Vec<MatchedPair> {
    let mut out = vec![];
    let mut entries: Vec<(u32, String, MatchedClip)> = vec![];
    for line in text.lines() {
        let line = line.trim();
        if line == "}" {
            let a = entries.iter().find(|e| e.0 == 0);
            let d = entries.iter().find(|e| e.0 == 1);
            if entries.len() == 2
                && let (Some(a), Some(d)) = (a, d)
            {
                out.push(MatchedPair { equipment: a.1.clone(), attacker: a.2.clone(), defender: d.2.clone() });
            }
            entries.clear();
            continue;
        }
        if !line.starts_with("entry") {
            continue;
        }
        // Tab-separated `name = value` fields.
        let mut alliance = 0;
        let mut equipment = String::new();
        let mut clip = MatchedClip::default();
        for field in line.split('\t').map(str::trim).filter(|f| f.contains('=')) {
            let Some((k, v)) = field.split_once('=') else { continue };
            let v = v.trim().trim_matches('"').to_owned();
            match k.trim() {
                "alliance" => alliance = v.parse().unwrap_or(0),
                "equipment_usage" => equipment = v,
                "start" => clip.start = v,
                "end" => clip.end = v,
                "filename" => clip.file = v,
                "rider_filename" => clip.rider = v,
                _ => {}
            }
        }
        entries.push((alliance, equipment, clip));
    }
    out
}

/// The state a man is in after a section of `slot` (a `file:` clip of a pair: its end state); none for a slot of the tables.
pub fn state_after<'a>(pairs: &'a [MatchedPair], slot: &str) -> Option<&'a str> {
    let file = slot.strip_prefix(crate::scene::FILE_SLOT)?;
    pairs.iter().find_map(|p| {
        if p.attacker.file == file {
            Some(p.attacker.end.as_str())
        } else if p.defender.file == file {
            Some(p.defender.end.as_str())
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "version 1\r\n\r\nmatched_combat\r\n{\r\n\t\tentry\t\talliance = 0\t\tequipment_usage = sword_shield\t\tstart = combat_ready\t\tend = attack_b\t\tfacing = front\t\tfilename = \"animations/rome2/human/battle/sword_and_shield/matched_combat/into/cr_to_atk_b_001.anim\"\t\trider_filename = \"\"\r\n\t\tentry\t\talliance = 1\t\tequipment_usage = sword_shield\t\tstart = combat_ready\t\tend = defend_2\t\tfacing = front\t\tfilename = \"animations/rome2/human/battle/sword_and_shield/matched_combat/into/cr_to_def_2_001.anim\"\t\trider_filename = \"\"\r\n}\r\n\r\nmatched_combat\r\n{\r\n\t\tentry\t\talliance = 0\t\tequipment_usage = sword\t\tstart = standing\t\tend = dead\t\tfacing = front\t\tfilename = \"animations/rome2/riders/a.anim\"\t\trider_filename = \"animations/rome2/riders/b.anim\"\r\n\t\tentry\t\talliance = 1\t\tequipment_usage = sword\t\tstart = standing\t\tend = standing\t\tfacing = front\t\tfilename = \"animations/rome2/riders/c.anim\"\t\trider_filename = \"animations/rome2/riders/d.anim\"\r\n}\r\n";

    #[test]
    fn pairs_are_read() {
        let pairs = parse(TEXT);
        assert_eq!(pairs.len(), 2);
        let p = &pairs[0];
        assert_eq!((p.equipment.as_str(), p.attacker.end.as_str(), p.defender.end.as_str()), ("sword_shield", "attack_b", "defend_2"));
        assert!(p.on_foot() && !pairs[1].on_foot());
        assert_eq!(p.kind(), "into");
        assert_eq!(state_after(&pairs, &format!("file:{}", p.defender.file)), Some("defend_2"));
        assert_eq!(state_after(&pairs, "ATTACK_1"), None);
    }
}
