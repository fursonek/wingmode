//! Push-to-talk speech to text for Wingmode.
//!
//! Everything runs on this machine: the microphone is read with `cpal`, and NVIDIA
//! Parakeet TDT 0.6B v3 (25 European languages, Polish included) or AI4Bharat IndicConformer
//! (Bangla and English) turns the audio into text through `sherpa-onnx` on the CPU. No audio
//! leaves the computer.
//!
//! Speech models are separate downloads and are not shipped with Wingmode. They are fetched
//! only when the user asks for them.

#[cfg(feature = "engine")]
pub mod capture;
pub mod endpoint;
#[cfg(feature = "engine")]
pub mod indic_tts;
pub mod model;
#[cfg(feature = "engine")]
mod ort_ffi;
#[cfg(feature = "engine")]
pub mod play;
#[cfg(feature = "engine")]
mod resample;
#[cfg(feature = "engine")]
pub mod stt;
#[cfg(feature = "engine")]
pub mod tts;

#[cfg(feature = "engine")]
pub use capture::{Recorder, Recording};
#[cfg(feature = "engine")]
pub use stt::{BanglaStt, Engine, Parakeet, Transcript};

/// What went wrong, in words fit to show the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceError(pub String);

impl std::fmt::Display for VoiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VoiceError {}

pub type Result<T> = std::result::Result<T, VoiceError>;

pub(crate) fn err(s: impl Into<String>) -> VoiceError {
    VoiceError(s.into())
}
