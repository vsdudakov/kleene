//! MCP over stdio (newline-delimited JSON-RPC 2.0): a client that offers a
//! server's tools as a [`crate::tools::ToolProvider`], and a server that offers
//! kleene's code index and memory to other agents (`kleene mcp`).

mod client;
mod deferred;
mod server;

pub use client::{McpClient, McpServerConfig, servers_in};
pub use deferred::{Connector, Deferred, DeferredServer, TOOL_SEARCH};
pub use server::{serve, serve_project};

pub const PROTOCOL: &str = "2025-06-18";
