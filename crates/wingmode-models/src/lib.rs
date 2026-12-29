//! Model providers, the planner prompt and the action line parser.
#![forbid(unsafe_code)]

pub mod anthropic;
pub mod catalog;
pub mod claude_code;
mod lines;
pub mod local;
pub mod openai_compat;
pub mod parse;
pub mod prompt;
pub mod select;

pub use anthropic::{Claude, ClaudeConfig};
pub use catalog::{ModelInfo, PROVIDERS, ProviderInfo};
pub use claude_code::ClaudeCode;
pub use openai_compat::{OpenAiCompat, OpenAiCompatConfig, Served, answering};
pub use parse::{ParseError, parse_line, parse_plan};
pub use select::{AnyProvider, KeyFrom, Setup};
