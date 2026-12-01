//! MCP over stdio (newline-delimited JSON-RPC 2.0): a client that offers a
//! server's tools as a [`crate::tools::ToolProvider`], and a server that offers
//! slm's code index and memory to other agents (`slm mcp`).

mod client;
mod server;

pub use client::{McpClient, McpServerConfig, servers_in};
pub use server::{serve, serve_project};

pub const PROTOCOL: &str = "2025-06-18";
