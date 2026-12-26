//! The headless audio layer (docs/plans/audio.md): it decodes the game's sound files to samples, knows the names of sounds, and
//! resolves what an event plays. No UI and no output device: the Audio tool plays what this gives it, and the Cinematic tool will.
//!
//! - [`decode`]: a WEM (Wwise Vorbis) to interleaved f32 samples.
//! - [`codebooks`]: Wwise's built-in Vorbis codebook library.
//! - [`names`]: names for Wwise IDs, from every source the game has.
//! - [`library`]: every bank indexed, and what an event plays ([`library::SoundLibrary::resolve`]).
//! - [`mix`]: sound events mixed to one stereo sound.
//! - [`bits`]: LSB-first bit reading and writing, as Vorbis packs its bits.

pub mod analysis;
pub mod anim_sounds;
pub mod bits;
pub mod codebooks;
pub mod decode;
pub mod edit;
pub mod encode;
pub mod export;
pub mod game_links;
pub mod import;
pub mod library;
pub mod mix;
pub mod music;
pub mod names;
pub mod recipes;
pub mod references;
pub mod setup_allocs;
pub mod sound_db;
pub mod trees;
pub mod unit_voices;

/// Why a sound could not be decoded.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("{0}")]
    Format(#[from] wce_audio_format::FormatError),

    #[error("not supported: {0}")]
    Unsupported(String),

    #[error("{0}")]
    Invalid(String),

    #[error("the Vorbis decoder: {0}")]
    Vorbis(String),
}

pub type Result<T> = std::result::Result<T, AudioError>;
