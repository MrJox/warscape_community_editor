//! Choices as words, for the editor's commands and the command line.

use wce_formats::texture_convert::TextureRole;

use crate::building::CATEGORIES;
use crate::clip::Carry;
use crate::look::{Choices, Side};
use crate::settings::{Kind, Purpose};

/// The words [`Choices::take`] knows, for a command's help.
pub const USAGE: &str = "[for=building|unit|ship|decal|campaign] [to=<game folder>] [role=colour|normal|...] [max_size=<pixels>] [kind=...] [overwrite]; for a \
     building [category=generic|fort_wall|gate|...] [sound=stone|wood|...] [hit_points=<n>] [burns=yes|no] [collision_3d=yes|no] \
     [joiner=yes|no] [auxiliary=yes|no] [gun=<gun type>] [fire_spacing=<metres>] [fps=<n>]; for a unit part [skeleton=<name>]; for an \
     animation [skeleton=<name>] [fps=<n>] [body=turn|move] [face=still|turn|move] [hands=still|turn|move]";

/// The value called `word`, or a message with the ones there are.
fn one_of<T: Copy + serde::Serialize>(word: &str, all: &[T]) -> Result<T, String> {
    let name = |v: &T| toml::Value::try_from(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let found = all.iter().find(|v| name(v).eq_ignore_ascii_case(word)).copied();
    found.ok_or_else(|| format!("'{word}' is none of {}", all.iter().map(name).collect::<Vec<_>>().join(", ")))
}

fn number<T: std::str::FromStr>(value: &str) -> Result<T, String> {
    value.parse().map_err(|_| format!("'{value}' is not a number for this"))
}

fn yes(value: &str) -> Result<bool, String> {
    match value {
        "yes" | "true" | "1" => Ok(true),
        "no" | "false" | "0" => Ok(false),
        _ => Err(format!("'{value}' is neither yes nor no")),
    }
}

impl Choices {
    /// Takes a word like `for=unit`. False: it is not a choice (a path).
    ///
    /// # Errors
    ///
    /// The choice has no such value.
    pub fn take(&mut self, word: &str) -> Result<bool, String> {
        if word == "overwrite" {
            self.overwrite = true;
            return Ok(true);
        }

        let Some((key, value)) = word.split_once('=') else { return Ok(false) };
        match key {
            "for" => self.purpose = Some(one_of(value, &Purpose::ALL)?),
            "to" => self.target = Some(value.to_owned()),
            "kind" => self.kind = Some(one_of(value, &Kind::ALL)?),
            "role" => self.role = Some(one_of(value, &TextureRole::ALL)?),
            "max_size" => self.max_size = Some(value.parse().map_err(|_| format!("'{value}' is not a number of pixels"))?),
            "category" => {
                let known = CATEGORIES.iter().find(|c| c.eq_ignore_ascii_case(value));
                let known = known.ok_or_else(|| format!("'{value}' is none of {}", CATEGORIES.join(", ")))?;
                self.building.category = Some((*known).to_owned());
            }

            "sound" => self.building.sound = Some(value.to_ascii_lowercase()),
            "hit_points" => self.building.hit_points = Some(number(value)?),
            "burns" => self.building.can_burn = Some(yes(value)?),
            "collision_3d" => self.building.collision_3d = Some(yes(value)?),
            "joiner" => self.building.joiner = Some(yes(value)?),
            "auxiliary" => self.building.auxiliary = Some(yes(value)?),
            "gun" => self.building.gun_type = Some(if value == "none" { String::new() } else { value.to_owned() }),
            "fire_spacing" => self.building.fire_spacing = Some(number(value)?),
            "fps" => {
                self.building.fps = Some(number(value)?);
                self.clip.fps = self.building.fps;
            }

            "body" => self.clip.body = Some(one_of(value, &Carry::ALL)?),
            "face" => self.clip.face = Some(one_of(value, &Carry::ALL)?),
            "hands" => self.clip.hands = Some(one_of(value, &Carry::ALL)?),
            "skeleton" => self.part.skeleton = Some(value.to_ascii_lowercase()),
            "from" => {
                self.side = Some(match value {
                    "original" => Side::Original,
                    "project" => Side::Project,
                    _ => return Err(format!("'{value}' is none of original, project")),
                });
            }

            _ => return Ok(false),
        }

        Ok(true)
    }

    /// Takes the choices out of a command's arguments; the others are what is left.
    ///
    /// # Errors
    ///
    /// [`Self::take`]'s.
    pub fn of(args: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut choices = Self::default();
        let mut rest = vec![];
        for a in args {
            if !choices.take(a)? {
                rest.push(a.clone());
            }
        }

        Ok((choices, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_choices_or_paths() {
        let words = |w: &str| Choices::of(&w.split(' ').map(str::to_owned).collect::<Vec<_>>());
        let (c, rest) = words("a=b.tga for=unit role=colour_and_data max_size=512 from=project overwrite c.tga").unwrap();
        assert_eq!(rest, ["a=b.tga", "c.tga"]);
        assert_eq!((c.purpose, c.role, c.max_size), (Some(Purpose::Unit), Some(TextureRole::ColourAndData), Some(512)));
        assert!(c.overwrite && c.side == Some(Side::Project));
        assert!(words("for=horse").unwrap_err().contains("building"));
        assert!(words("max_size=big").is_err());
    }
}
