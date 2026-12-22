//! Model Context Protocol for Wingmode, in both directions.
//!
//! - [`server`]: another agent (Claude Code, Cursor, Codex) uses Wingmode's eyes and hands. The
//!   person still sees every action, answers every hold on their own screen and can take the
//!   controls back at any moment.
//! - [`client`]: a flight uses the tools of other MCP servers instead of clicking through a
//!   screen.
//! - [`setup`]: what to paste where, to give Wingmode to another agent.
#![forbid(unsafe_code)]

pub mod client;
pub mod server;
pub mod setup;
