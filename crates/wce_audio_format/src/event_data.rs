//! `audio/event_data.dat`: the game's list of sound events, state groups, dialogue events and game parameters (Attila; both of Rome
//! 2's copies have the same layout). Integers are u32, strings a u32 length and UTF-8. Six sections, in order (docs/formats/sound_data.md):
//!
//! 1. events: name + a 4-byte value read as f32 (0 for most; its meaning is not known yet);
//! 2. and 3. two lists of state groups: name + state names;
//! 4. dialogue events: name + the IDs of the state groups they switch on;
//! 5. game parameters (settings): names;
//! 6. dialogue trees: a dialogue event's ID, then (state ID, child state IDs) pairs.
//!
//! Every string hashes ([`crate::fnv::id`]) to an ID the banks use: the file is a source of names.
//!
//! Three Kingdoms' file differs: each event has a u32 after its value (1 for 38,531 of the game's 38,636 events, 0 for 105; its
//! meaning is not known), section 5's game parameters have a min and a max, section 6 is a list of names, and a section 7 follows: per
//! language, events and a volume ([`ThreeKingdoms`]). It has no dialogue trees.

use crate::io::{Put, Reader};
use crate::{FormatError, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct EventData {
    pub events: Vec<(String, f32)>,
    pub state_groups: Vec<StateGroup>,
    /// The second list of state groups (mixer states, music, animation pools...).
    pub state_groups_2: Vec<StateGroup>,
    pub dialogue_events: Vec<(String, Vec<u32>)>,
    pub game_parameters: Vec<String>,
    pub dialogue_trees: Vec<DialogueTree>,
    /// Three Kingdoms' layout's own parts (`None`: Attila's layout).
    pub three_kingdoms: Option<ThreeKingdoms>,
}

/// What Three Kingdoms' `event_data.dat` has besides Attila's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreeKingdoms {
    /// Per event, the u32 after its value: 1 for nearly all, 0 for the others (see the module).
    pub event_flags: Vec<u32>,
    /// Per game parameter, its min and max.
    pub parameter_ranges: Vec<(f32, f32)>,
    /// Section 6's names.
    pub names: Vec<String>,
    /// Per language, (event, volume); `None` when the file ends before this section.
    pub language_volumes: Option<Vec<(String, Vec<(String, f32)>)>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateGroup {
    pub name: String,
    pub states: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogueTree {
    pub dialogue_event: u32,
    pub nodes: Vec<(u32, Vec<u32>)>,
}

fn string(r: &mut Reader) -> Result<String> {
    let n = r.count(1)?;
    String::from_utf8(r.take(n)?.to_vec()).map_err(|_| FormatError::Invalid("a name is not UTF-8".into()))
}

fn ids(r: &mut Reader) -> Result<Vec<u32>> {
    let n = r.count(4)?;
    (0..n).map(|_| r.u32()).collect()
}

fn groups(r: &mut Reader) -> Result<Vec<StateGroup>> {
    let n = r.count(8)?;
    (0..n)
        .map(|_| {
            let name = string(r)?;
            let count = r.count(4)?;
            Ok(StateGroup { name, states: (0..count).map(|_| string(r)).collect::<Result<_>>()? })
        })
        .collect()
}

impl EventData {
    /// Reads the file.
    ///
    /// # Errors
    ///
    /// Fails when a section runs past the end of the file or bytes are left after the last one.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::read_attila(bytes).or_else(|e| Self::read_three_kingdoms(bytes).map_err(|_| e))
    }

    /// Three Kingdoms' layout.
    ///
    /// # Errors
    ///
    /// Fails when a section runs past the end of the file or bytes are left after the last one.
    pub fn read_three_kingdoms(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let mut tk = ThreeKingdoms::default();
        let n = r.count(12)?;
        let mut events = Vec::with_capacity(n);
        for _ in 0..n {
            events.push((string(&mut r)?, r.f32()?));
            tk.event_flags.push(r.u32()?);
        }
        let state_groups = groups(&mut r)?;
        let state_groups_2 = groups(&mut r)?;
        let n = r.count(8)?;
        let dialogue_events = (0..n).map(|_| Ok((string(&mut r)?, ids(&mut r)?))).collect::<Result<_>>()?;
        let n = r.count(12)?;
        let mut game_parameters = Vec::with_capacity(n);
        for _ in 0..n {
            game_parameters.push(string(&mut r)?);
            tk.parameter_ranges.push((r.f32()?, r.f32()?));
        }
        let n = r.count(4)?;
        tk.names = (0..n).map(|_| string(&mut r)).collect::<Result<_>>()?;
        if r.left() != 0 {
            let n = r.count(8)?;
            let mut languages = Vec::with_capacity(n);
            for _ in 0..n {
                let language = string(&mut r)?;
                let count = r.count(8)?;
                let entries = (0..count).map(|_| Ok((string(&mut r)?, r.f32()?))).collect::<Result<_>>()?;
                languages.push((language, entries));
            }
            tk.language_volumes = Some(languages);
        }
        if r.left() != 0 {
            return Err(FormatError::Invalid(format!("{} bytes left after the last section", r.left())));
        }

        Ok(Self {
            events,
            state_groups,
            state_groups_2,
            dialogue_events,
            game_parameters,
            dialogue_trees: vec![],
            three_kingdoms: Some(tk),
        })
    }

    fn read_attila(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let n = r.count(8)?;
        let events = (0..n).map(|_| Ok((string(&mut r)?, r.f32()?))).collect::<Result<_>>()?;
        let state_groups = groups(&mut r)?;
        let state_groups_2 = groups(&mut r)?;
        let n = r.count(8)?;
        let dialogue_events = (0..n).map(|_| Ok((string(&mut r)?, ids(&mut r)?))).collect::<Result<_>>()?;
        let n = r.count(4)?;
        let game_parameters = (0..n).map(|_| string(&mut r)).collect::<Result<_>>()?;
        let n = r.count(8)?;
        let dialogue_trees = (0..n)
            .map(|_| {
                let dialogue_event = r.u32()?;
                let count = r.count(8)?;
                let nodes = (0..count).map(|_| Ok((r.u32()?, ids(&mut r)?))).collect::<Result<_>>()?;
                Ok(DialogueTree { dialogue_event, nodes })
            })
            .collect::<Result<_>>()?;
        if r.left() != 0 {
            return Err(FormatError::Invalid(format!("{} bytes left after the last section", r.left())));
        }

        Ok(Self { events, state_groups, state_groups_2, dialogue_events, game_parameters, dialogue_trees, three_kingdoms: None })
    }

    /// Writes the file. What [`EventData::read`] read comes back byte for byte.
    pub fn write(&self) -> Vec<u8> {
        fn put_str(out: &mut Vec<u8>, s: &str) {
            out.put_u32(s.len() as u32);
            out.extend_from_slice(s.as_bytes());
        }
        fn put_groups(out: &mut Vec<u8>, groups: &[StateGroup]) {
            out.put_u32(groups.len() as u32);
            for g in groups {
                put_str(out, &g.name);
                out.put_u32(g.states.len() as u32);
                g.states.iter().for_each(|s| put_str(out, s));
            }
        }

        let mut out = vec![];
        let tk = self.three_kingdoms.as_ref();
        out.put_u32(self.events.len() as u32);
        for (k, (name, value)) in self.events.iter().enumerate() {
            put_str(&mut out, name);
            out.put_f32(*value);
            if let Some(tk) = tk {
                out.put_u32(tk.event_flags.get(k).copied().unwrap_or(1));
            }
        }

        put_groups(&mut out, &self.state_groups);
        put_groups(&mut out, &self.state_groups_2);
        out.put_u32(self.dialogue_events.len() as u32);
        for (name, groups) in &self.dialogue_events {
            put_str(&mut out, name);
            out.put_u32(groups.len() as u32);
            groups.iter().for_each(|g| out.put_u32(*g));
        }

        out.put_u32(self.game_parameters.len() as u32);
        if let Some(tk) = tk {
            for (k, p) in self.game_parameters.iter().enumerate() {
                put_str(&mut out, p);
                let (min, max) = tk.parameter_ranges.get(k).copied().unwrap_or((0.0, 100.0));
                out.put_f32(min);
                out.put_f32(max);
            }
            out.put_u32(tk.names.len() as u32);
            tk.names.iter().for_each(|n| put_str(&mut out, n));
            if let Some(languages) = &tk.language_volumes {
                out.put_u32(languages.len() as u32);
                for (language, entries) in languages {
                    put_str(&mut out, language);
                    out.put_u32(entries.len() as u32);
                    for (name, v) in entries {
                        put_str(&mut out, name);
                        out.put_f32(*v);
                    }
                }
            }
            return out;
        }
        self.game_parameters.iter().for_each(|p| put_str(&mut out, p));
        out.put_u32(self.dialogue_trees.len() as u32);
        for tree in &self.dialogue_trees {
            out.put_u32(tree.dialogue_event);
            out.put_u32(tree.nodes.len() as u32);
            for (state, children) in &tree.nodes {
                out.put_u32(*state);
                out.put_u32(children.len() as u32);
                children.iter().for_each(|c| out.put_u32(*c));
            }
        }

        out
    }

    /// Every name the file holds (events, groups, states, dialogue events, game parameters), for the name index.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let groups = self.state_groups.iter().chain(&self.state_groups_2);
        self.events
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(groups.flat_map(|g| std::iter::once(g.name.as_str()).chain(g.states.iter().map(String::as_str))))
            .chain(self.dialogue_events.iter().map(|(n, _)| n.as_str()))
            .chain(self.game_parameters.iter().map(String::as_str))
            .chain(self.three_kingdoms.iter().flat_map(|tk| tk.names.iter().map(String::as_str)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let data = EventData {
            events: vec![("Battle_Order_VO_Mute".into(), 0.0), ("Some_Event".into(), 133.0)],
            state_groups: vec![StateGroup { name: "VO_battle_culture".into(), states: vec!["Roman".into(), "Nomad".into()] }],
            state_groups_2: vec![],
            dialogue_events: vec![("battle_vo_disembarking".into(), vec![720_515_004, 2_851_864_456])],
            game_parameters: vec!["meter_advice".into()],
            dialogue_trees: vec![DialogueTree { dialogue_event: 3_427_422_450, nodes: vec![(1_787_064_993, vec![3_206_234_756])] }],
            three_kingdoms: None,
        };
        let bytes = data.write();
        assert_eq!(EventData::read(&bytes).unwrap(), data);
        assert!(EventData::read(&bytes[..bytes.len() - 1]).is_err());
        // 2 events, a group and its 2 states, a dialogue event, a game parameter.
        assert_eq!(data.names().count(), 7);
    }

    #[test]
    fn three_kingdoms_last_section_may_be_missing_or_empty() {
        // One event (its value and flag), one game parameter (its range), one name; the other sections empty.
        let mut bytes = vec![];
        let text = |out: &mut Vec<u8>, s: &str| {
            out.put_u32(s.len() as u32);
            out.extend_from_slice(s.as_bytes());
        };
        bytes.put_u32(1);
        text(&mut bytes, "Some_Event");
        bytes.put_f32(400.0);
        bytes.put_u32(0);
        (0..3).for_each(|_| bytes.put_u32(0));
        bytes.put_u32(1);
        text(&mut bytes, "Fire_Intensity");
        bytes.put_f32(0.0);
        bytes.put_f32(100.0);
        bytes.put_u32(1);
        text(&mut bytes, "Some_Name");
        assert_eq!(EventData::read(&bytes).unwrap().write(), bytes);

        // The languages' section with no language in it.
        bytes.put_u32(0);
        assert_eq!(EventData::read(&bytes).unwrap().write(), bytes);
    }
}
