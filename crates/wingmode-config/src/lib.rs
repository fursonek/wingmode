//! Settings and secrets. API keys are kept in the operating system's credential store
//! (Windows Credential Manager), never in a file Wingmode writes.

pub mod mcp;
pub mod paths;
pub mod secrets;
pub mod settings;

pub use mcp::{McpServer, McpServers};
pub use secrets::{Secret, clean_key, mask, read_hidden_line, validate_key};
pub use settings::Settings;
