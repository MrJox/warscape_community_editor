//! The game's matched combat (`animations/matched_combat/attila_generated.txt`): pairs of clips made for two in one space, an
//! attacker's (alliance 0) and a defender's (alliance 1), each from a state to a state (`combat_ready`, `attack_a`.., `defend_1`..,
//! `dead`, `standing`, `charging`, `rider_dead`). A pair's two clips play together, as sections of two units; an end state is the next
//! pair's start. Men on foot, riders (a mount's clip and its rider's: horses, camels, elephants) and animals (war dogs) fight so.

/// The file the game reads its pairs from.
pub const MATCHED_COMBAT_FILE: &str = "animations/matched_combat/attila_generated.txt";

/// Between the man's clip and his mount's in a rider's `file:` slot (`file:<rider's>|<mount's>`).
pub const MOUNT_SEPARATOR: char = '|';

/// One side of a pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchedClip {
    /// The man's clip (a mount's, for a rider), and the rider's when he rides.
    pub file: String,
    pub rider: String,
    pub start: String,
    pub end: String,
}

/// Who plays a side of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fighter {
    /// A man on foot.
    Man,
    /// A rider and his mount.
    Rider,
    /// An animal on its own (a war dog).
    Animal,
}

impl MatchedClip {
    pub fn fighter(&self) -> Fighter {
        if !self.rider.is_empty() {
            Fighter::Rider
        } else if self.file.contains("/animals/") {
            Fighter::Animal
        } else {
            Fighter::Man
        }
    }

    /// The slot a section plays it by: `file:<clip>`, a rider's `file:<rider's clip>|<mount's clip>`.
    pub fn slot(&self) -> String {
        if self.rider.is_empty() {
            format!("{}{}", crate::scene::FILE_SLOT, self.file)
        } else {
            format!("{}{}{MOUNT_SEPARATOR}{}", crate::scene::FILE_SLOT, self.rider, self.file)
        }
    }

    /// Whether a `file:` slot plays this side.
    pub fn plays(&self, slot: &str) -> bool {
        slot.strip_prefix(crate::scene::FILE_SLOT).is_some_and(|f| {
            let man = f.split(MOUNT_SEPARATOR).next().unwrap_or(f);
            if self.rider.is_empty() { man == self.file } else { man == self.rider }
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchedPair {
    /// What the men hold (`sword_shield`, `spear_shield`, `falx`...); an animal or mount's kind for theirs (`mastiff`, `camel`...).
    pub equipment: String,
    pub attacker: MatchedClip,
    pub defender: MatchedClip,
}

impl MatchedPair {
    /// Men on foot on both sides.
    pub fn on_foot(&self) -> bool {
        self.attacker.fighter() == Fighter::Man && self.defender.fighter() == Fighter::Man
    }

    /// What kind of fight: the folder after `matched_combat/` (`into`, `attack`, `defend`, `counter`, `kill`, `death`, `formation`,
    /// `ridervrider`, `camelvhorse`...), an animal's `animal`.
    pub fn kind(&self) -> &str {
        let file = &self.attacker.file;
        let after = file.find("matched_combat/").map_or("", |i| &file[i + "matched_combat/".len()..]);
        match after.split_once('/') {
            Some((kind, _)) => kind,
            None => "animal",
        }
    }

    /// How a picker names it: what they hold, the kind, who each side is and its states.
    pub fn label(&self) -> String {
        let state = |c: &MatchedClip| {
            let who = match c.fighter() {
                Fighter::Man => "",
                Fighter::Rider => "rider ",
                Fighter::Animal => "animal ",
            };
            format!("{who}{} > {}", c.start, c.end)
        };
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
    pairs.iter().find_map(|p| {
        if p.attacker.plays(slot) {
            Some(p.attacker.end.as_str())
        } else if p.defender.plays(slot) {
            Some(p.defender.end.as_str())
        } else {
            None
        }
    })
}

/// A man's root on the ground: x, z (metres) and a heading (radians, `atan2(x, z)` of the way it points: a turn adds to it).
pub type Root = [f32; 3];

/// `p` turned by `turn` (radians) as a section's place turns its clip: `atan2(x, z)` grows by `turn`.
pub fn turned(turn: f32, [x, z]: [f32; 2]) -> [f32; 2] {
    let (s, c) = turn.sin_cos();
    [x * c + z * s, -x * s + z * c]
}

/// A root seen through a place (x, z, turn in radians): where a clip's root goes once the place moves and turns it.
pub fn placed(place: [f32; 3], r: Root) -> Root {
    let [x, z] = turned(place[2], [r[0], r[1]]);
    [x + place[0], z + place[1], r[2] + place[2]]
}

/// Paths at least this far from the pair's own distance between the men are not fitted together: the pair is placed on the first
/// man alone (the other comes into it).
const FIT_BOTH_WITHIN: f32 = 0.5;

/// The place (x, z, turn in radians) of a pair's space where its clips start from where the men are: `a0`, `b0` the pair's roots at
/// its start (its space), `a1` where the first man is now, `b1` the other (in the same frame as `a1`), if known. Both known and about
/// as far apart as the pair has them: the pair's line laid on theirs (each man off by half the difference); else on the first man,
/// his place and heading.
pub fn fit_pair(a0: Root, b0: Root, a1: Root, b1: Option<Root>) -> [f32; 3] {
    let gap = |a: Root, b: Root| (b[0] - a[0], b[1] - a[1]);
    let d0 = gap(a0, b0);
    let both = b1.filter(|&b1| {
        let d1 = gap(a1, b1);
        d0.0.hypot(d0.1) > 1e-3 && (d1.0.hypot(d1.1) - d0.0.hypot(d0.1)).abs() < FIT_BOTH_WITHIN
    });
    let (turn, from, to) = match both {
        Some(b1) => {
            let d1 = gap(a1, b1);
            let mid = |a: Root, b: Root| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            (d1.0.atan2(d1.1) - d0.0.atan2(d0.1), mid(a0, b0), mid(a1, b1))
        }
        None => (a1[2] - a0[2], [a0[0], a0[1]], [a1[0], a1[1]]),
    };
    let [x, z] = turned(turn, from);
    let turn = (turn + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    [to[0] - x, to[1] - z, turn]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Root, b: Root) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn a_pair_is_laid_on_both_men() {
        // The pair's men 1.4 m apart along z; the men stand 1.4 m apart along x, the first at (2, 3).
        let (a0, b0) = ([0.1, -0.2, 0.3], [0.1, 1.2, 3.4]);
        let (a1, b1) = ([2.0, 3.0, 0.0], [3.4, 3.0, 0.0]);
        let place = fit_pair(a0, b0, a1, Some(b1));
        assert!(near(placed(place, a0), a1) && near(placed(place, b0), b1), "{place:?}");
    }

    #[test]
    fn a_pair_far_from_the_other_is_laid_on_the_first() {
        let (a0, b0) = ([0.1, -0.2, 0.3], [0.1, 1.2, 3.4]);
        let a1 = [2.0, 3.0, 1.0];
        let place = fit_pair(a0, b0, a1, Some([20.0, 3.0, 0.0]));
        let at = placed(place, a0);
        assert!(near(at, a1) && (at[2] - a1[2]).abs() < 1e-4, "{place:?}");
        assert_eq!(fit_pair(a0, b0, a1, None), place);
    }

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
        // A rider's side plays his clip and his mount's.
        let r = &pairs[1].attacker;
        assert_eq!(r.fighter(), Fighter::Rider);
        assert_eq!(r.slot(), "file:animations/rome2/riders/b.anim|animations/rome2/riders/a.anim");
        assert_eq!(state_after(&pairs, &r.slot()), Some("dead"));
    }
}
