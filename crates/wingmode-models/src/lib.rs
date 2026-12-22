//! Model providers, the planner prompt and the action line parser.
#![forbid(unsafe_code)]

pub mod anthropic;
pub mod catalog;
mod lines;
pub mod openai_compat;
pub mod parse;
pub mod prompt;
pub mod select;

pub use anthropic::{Claude, ClaudeConfig};
pub use catalog::{ModelInfo, PROVIDERS, ProviderInfo};
pub use openai_compat::{OpenAiCompat, OpenAiCompatConfig};
pub use parse::{ParseError, parse_line, parse_plan};
pub use select::{AnyProvider, ProviderKind, kind_from_env};
