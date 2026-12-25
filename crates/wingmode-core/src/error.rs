use std::fmt;

use thiserror::Error;

/// What went wrong between Wingmode and a model, sorted by what the person can do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// No key, or one the service does not accept.
    Key,
    /// The account has no credit left, or reached its spending cap.
    Credit,
    /// Too many requests: wait a little.
    RateLimit,
    /// The service is overloaded or failed on its side.
    Busy,
    /// No connection, or no answer in time.
    Unreachable,
    /// The model does not exist, or this key may not use it, or it cannot see pictures.
    Model,
    /// The model declined the request.
    Refused,
    /// The service did not accept the request for another reason.
    Rejected,
}

/// A model service that did not answer. `Display` is a sentence for the person; `detail` is what
/// the service said, for the logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub trouble: Trouble,
    pub text: String,
    pub detail: String,
}

impl ServiceError {
    /// `service` is the name shown to the person, such as `Claude` or `OpenAI`.
    pub fn new(service: &str, trouble: Trouble, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let text = match trouble {
            Trouble::Key => {
                format!("{service} did not accept the API key. Add a working key in Settings.")
            }
            Trouble::Credit => {
                format!("The {service} account is out of credit. Top it up, then try again.")
            }
            Trouble::RateLimit => {
                format!("{service} asked to slow down. Try again in a minute.")
            }
            Trouble::Busy => format!("{service} is busy right now. Try again in a minute."),
            Trouble::Unreachable => {
                format!("Could not reach {service}. Check the internet connection and try again.")
            }
            Trouble::Model => {
                format!("{service} has no such model for this key. Pick another in Settings.")
            }
            Trouble::Refused => {
                format!("{service} declined this step. Try saying the task differently.")
            }
            Trouble::Rejected => format!("{service} did not accept the request: {detail}"),
        };
        Self {
            trouble,
            text,
            detail,
        }
    }

    /// The same trouble with a more helpful sentence.
    pub fn say(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// The service is there, but its answer did not come in time.
    pub fn slow(service: &str, detail: impl Into<String>) -> Self {
        Self::new(service, Trouble::Unreachable, detail).say(format!(
            "{service} took too long to answer. Try again, or give it more time in Settings, under Flight."
        ))
    }

    /// Asking again a moment later may work.
    pub fn is_transient(&self) -> bool {
        matches!(
            self.trouble,
            Trouble::RateLimit | Trouble::Busy | Trouble::Unreachable
        )
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for ServiceError {}

/// Errors shared across Wingmode crates.
#[derive(Debug, Error)]
pub enum Error {
    #[error("not supported on this platform: {0}")]
    Unsupported(&'static str),
    #[error("screen capture failed: {0}")]
    Capture(String),
    #[error("input injection failed: {0}")]
    Input(String),
    /// A model's reply that makes no sense, or a client that could not be set up.
    #[error("model request failed: {0}")]
    Model(String),
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error("could not read the plan: {0}")]
    Parse(String),
    /// A target from an earlier view is gone or moved; plan again from a fresh view.
    #[error("{0}")]
    Stale(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// The model could not answer right now: asking again may work.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Service(e) if e.is_transient())
    }

    /// What went wrong with the model service, if that is what went wrong.
    pub fn trouble(&self) -> Option<Trouble> {
        match self {
            Self::Service(e) => Some(e.trouble),
            _ => None,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_error_names_the_service_and_what_to_do() {
        let e = Error::from(ServiceError::new("OpenAI", Trouble::Key, "HTTP 401"));
        assert_eq!(
            e.to_string(),
            "OpenAI did not accept the API key. Add a working key in Settings."
        );
        assert!(!e.is_transient());
        assert_eq!(e.trouble(), Some(Trouble::Key));
        let e = Error::from(ServiceError::new("Claude", Trouble::Busy, "HTTP 529"));
        assert!(e.is_transient());
        assert!(!Error::Model("x".into()).is_transient());
    }
}
