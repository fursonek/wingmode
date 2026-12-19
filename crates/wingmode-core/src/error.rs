use thiserror::Error;

/// Errors shared across Wingmode crates.
#[derive(Debug, Error)]
pub enum Error {
    #[error("not supported on this platform: {0}")]
    Unsupported(&'static str),
    #[error("screen capture failed: {0}")]
    Capture(String),
    #[error("input injection failed: {0}")]
    Input(String),
    #[error("model request failed: {0}")]
    Model(String),
    #[error("could not read the plan: {0}")]
    Parse(String),
    /// A target from an earlier view is gone or moved; plan again from a fresh view.
    #[error("{0}")]
    Stale(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
