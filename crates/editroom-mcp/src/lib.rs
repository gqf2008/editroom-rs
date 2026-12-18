//! Cross-platform MCP server and stdio bridge for editroom-rs.
//!
//! Two transports share one protocol and one tool set:
//! - `editroom-mcp --http <project|new>`: an MCP Streamable HTTP endpoint on
//!   `127.0.0.1` (default port 47920) that accepts only loopback `Host`/
//!   `Origin` headers, answers JSON-RPC 2.0 (`initialize`, `ping`,
//!   `tools/list`, `tools/call`, `resources/*`, `prompts/list`) and runs
//!   tool calls one at a time on a worker thread owning the headless
//!   [`editroom_editor::Editor`].
//! - `editroom-mcp --stdio`: newline-delimited JSON-RPC on stdin/stdout,
//!   backed by the same handlers in-process.
//!
//! The tool set follows the original app's `MCP/MCPTools.swift`; tools the
//! headless editor core cannot perform yet answer with a clear `unsupported`
//! error instead of pretending (see `docs/evidence/p2/mcp/REPORT.md`).

#![forbid(unsafe_code)]

mod analysis;
mod cli;
mod download;
mod engine;
mod http;
mod protocol;
mod server;
mod settings;
mod stdio;
mod tools;
mod util;
mod worker;

pub use cli::run_cli;
pub use server::{DEFAULT_PORT, InitialProject, McpServer, McpServerConfig};
