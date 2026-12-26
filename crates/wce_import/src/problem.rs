//! What an import has to say about an asset.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Put right, or decided, without asking.
    Note,

    /// Imported all the same.
    Warning,

    /// Not imported until somebody decides: the message says how to answer.
    Question,

    /// Can't be imported like this.
    Error,
}

/// The choice that answers a question ([`crate::Choices`]): a dialog shows it there, a command line names its word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Kind,
    Role,
    Purpose,
    Target,
    Side,
    Overwrite,
    Skeleton,
}

impl Answer {
    /// How a command answers.
    fn words(self) -> &'static str {
        match self {
            Self::Kind => "kind=building, unit_part, prop, campaign_model, clip or skeleton",
            Self::Role => "role=colour and so on",
            Self::Purpose => "for=unit and so on",
            Self::Target => "to=<folder of the game>",
            Self::Side => "from=project or from=original",
            Self::Overwrite => "overwrite",
            Self::Skeleton => "skeleton=rome_man_game, for example",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub level: Level,

    /// What is wrong and what to do about it, in the artist's words.
    pub text: String,

    /// The choice that would settle it.
    pub answer: Option<Answer>,
}

impl Problem {
    pub fn note(text: impl Into<String>) -> Self {
        Self { level: Level::Note, text: text.into(), answer: None }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self { level: Level::Warning, text: text.into(), answer: None }
    }

    pub fn question(answer: Answer, text: impl Into<String>) -> Self {
        Self { level: Level::Question, text: text.into(), answer: Some(answer) }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self { level: Level::Error, text: text.into(), answer: None }
    }

    /// Names the choice that would make it otherwise.
    #[must_use]
    pub fn answered_by(mut self, answer: Answer) -> Self {
        self.answer = Some(answer);
        self
    }

    /// If it keeps the asset from being imported.
    pub fn blocks(&self) -> bool {
        self.level >= Level::Question
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Note => "note",
            Level::Warning => "warning",
            Level::Question => "to decide",
            Level::Error => "error",
        };
        write!(f, "{level}: {}", self.text)?;
        self.answer.map_or(Ok(()), |a| write!(f, " ({})", a.words()))
    }
}
