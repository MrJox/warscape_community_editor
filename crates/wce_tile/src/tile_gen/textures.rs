//! The textures stage (docs/plans/tile_generator.md, "Natural tiles rework"): texture rules (`texture_rules`) that make the ground's
//! textures follow the generated landform, so its hills and woods sit in the ground rather than on it: rock on the steep faces and
//! scree under them, silt down the gullies the erosion cut (where water runs), mud in the hollows, drier grass on the crests. The woods'
//! floors come with their biomes. The editor puts the rules in the tile's texture rules, after its own, each named [`PREFIX`] first,
//! and takes them away again when the tile is generated again or the generator removed.
//!
//! Settings: `rock_slope` (degrees where rock takes over, 32), `scree` (0 to 1, how strongly scree shows under the rock, 0.5),
//! `silt` (0 to 1, 0.6), `hollows` (0 to 1, the mud in hollows, 0.5), `crests` (0 to 1, the drier grass on crests, 0.5); a rule at 0
//! is left out.

use super::noise::Rng;
use super::profile::Params;
use super::{Context, Output, Stage};
use super::{Knob, KnobKind, KnobUnit};
use crate::texture_rules::{Breakup, Range, Rule};

pub struct Textures;

/// The generated rules' names start with this.
pub const PREFIX: &str = "Generated: ";

/// The groups, as the built-in rules name them (the first the tile has); rock falls back to mud (bare earth) where a tile set has no
/// rock: the steppes' sand is near white and reads as snow on a slope.
const GRASS: &str = "grass|grass_a|grass_b";
const MUD: &str = "mud|mud_a|mud_b|settlement_2";
const ROCK: &str = "rock|rock_b|mountain|settlement_3|mud|mud_a|mud_b";

impl Stage for Textures {
    fn kind(&self) -> &'static str {
        "textures"
    }

    fn knobs(&self) -> &'static [Knob] {
        &[Knob {
            key: "rock_slope",
            label: "Rock from",
            help: "The slope rock shows from",
            kind: KnobKind::Number { min: 15.0, max: 60.0, whole: false, unit: KnobUnit::Degrees },
        }]
    }

    fn run(&self, _cx: &Context, params: &Params, seed: u64) -> Result<Output, String> {
        let mut rng = Rng::new(seed);
        let rock_slope = params.number("rock_slope", 32.0).clamp(5.0, 85.0) as f32;
        let strength = |key: &str, default: f64| params.number(key, default).clamp(0.0, 1.0) as f32;
        let mut seed_of = || (rng.next_u64() % 100_000) as u32;
        let named = |name: &str| format!("{PREFIX}{name}");
        let mut rules = vec![];

        let crests = strength("crests", 0.5);
        if crests > 0.0 {
            rules.push(Rule {
                name: named("Drier grass on crests"),
                group: GRASS.to_owned(),
                variation: 1.5,
                strength: crests,
                hollow: Some(Range { lo: None, hi: Some(-0.6), fade: 0.8 }),
                hollow_radius: 30.0,
                breakup: Some(Breakup { scale: 30.0, amount: 0.7 }),
                seed: seed_of(),
                ..Rule::default()
            });
        }

        let hollows = strength("hollows", 0.5);
        if hollows > 0.0 {
            rules.push(Rule {
                name: named("Mud in hollows"),
                group: MUD.to_owned(),
                variation: 1.0,
                strength: hollows,
                slope: Some(Range { lo: None, hi: Some(15.0), fade: 8.0 }),
                hollow: Some(Range { lo: Some(0.6), hi: None, fade: 0.5 }),
                hollow_radius: 20.0,
                breakup: Some(Breakup { scale: 15.0, amount: 0.7 }),
                seed: seed_of(),
                ..Rule::default()
            });
        }

        let silt = strength("silt", 0.6);
        if silt > 0.0 {
            rules.push(Rule {
                name: named("Silt where water runs"),
                group: MUD.to_owned(),
                variation: 3.0,
                strength: silt,
                slope: Some(Range { lo: None, hi: Some(30.0), fade: 8.0 }),
                flow: Some(Range { lo: Some(0.5), hi: None, fade: 0.2 }),
                breakup: Some(Breakup { scale: 6.0, amount: 0.6 }),
                seed: seed_of(),
                ..Rule::default()
            });
        }

        let scree = strength("scree", 0.5);
        if scree > 0.0 {
            rules.push(Rule {
                name: named("Scree under the rock"),
                group: ROCK.to_owned(),
                variation: 2.0,
                strength: scree,
                slope: Some(Range { lo: Some(rock_slope - 10.0), hi: None, fade: 8.0 }),
                breakup: Some(Breakup { scale: 5.0, amount: 0.9 }),
                seed: seed_of(),
                ..Rule::default()
            });
        }

        rules.push(Rule {
            name: named("Rock on steep faces"),
            group: ROCK.to_owned(),
            variation: 0.0,
            strength: 1.0,
            slope: Some(Range { lo: Some(rock_slope), hi: None, fade: 10.0 }),
            breakup: Some(Breakup { scale: 20.0, amount: 0.5 }),
            seed: seed_of(),
            ..Rule::default()
        });

        Ok(Output { summary: format!("textures: {} rule(s), rock from {rock_slope:.0} deg", rules.len()), rules, ..Output::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::super::profile::{Profile, StageConfig};
    use super::super::record::Record;
    use super::super::run;
    use super::super::tests::{claims_of, grid};
    use super::*;

    #[test]
    fn the_textures_stage_names_its_rules_and_leaves_out_those_at_0() {
        let g = grid(2);
        let p = Profile {
            name: "test".to_owned(),
            description: String::new(),
            tile_sets: vec![],
            relief: (10.0, 20.0),
            stages: vec![StageConfig {
                kind: "textures".to_owned(),
                id: String::new(),
                params: toml::from_str("rock_slope = 28\ncrests = 0").unwrap(),
            }],
        };
        let outs = run(&p, &g, &vec![0.0; g.pixels()], claims_of(&g), &Record::new(3, "test"), &|_| false).unwrap();
        let rules = &outs[0].output.rules;
        assert_eq!(rules.len(), 4);
        assert!(rules.iter().all(|r| r.name.starts_with(PREFIX)));
        let rock = rules.iter().find(|r| r.name.ends_with("Rock on steep faces")).unwrap();
        assert_eq!(rock.slope.unwrap().lo, Some(28.0));
    }
}
