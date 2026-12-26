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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub level: Level,

    /// What is wrong and what to do about it, in the artist's words.
    pub text: String,
}

impl Problem {
    pub fn note(text: impl Into<String>) -> Self {
        Self { level: Level::Note, text: text.into() }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self { level: Level::Warning, text: text.into() }
    }

    pub fn question(text: impl Into<String>) -> Self {
        Self { level: Level::Question, text: text.into() }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self { level: Level::Error, text: text.into() }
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
        write!(f, "{level}: {}", self.text)
    }
}
