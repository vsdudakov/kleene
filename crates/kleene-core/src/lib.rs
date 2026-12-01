//! `kleene-core`: a flow engine for small local coding models.
//!
//! Build a [`Session`] from a [`Config`] (and tool providers of your own),
//! then either call [`Session::run`] with an [`Io`] of yours, or [`spawn`] it
//! and drive it with [`Command`]s while reading [`Event`]s. A run ends with a
//! [`RunResult`] whose [`report`](RunResult::report) ends with `Outcome: <word>`.
//! The core reads no environment and knows no terminal.

pub mod agents;
pub mod artifacts;
pub mod authority;
pub mod bench;
pub mod budget;
pub mod checks;
pub mod code_index;
pub mod commands;
pub mod commit;
pub mod config;
pub mod conversation;
pub mod engine;
pub mod events;
pub mod flow;
pub mod hooks;
pub mod instructions;
pub mod interrupt;
pub mod languages;
pub mod leases;
pub mod mcp;
pub mod memory;
pub mod model;
pub mod planning;
pub mod process;
pub mod project;
pub mod rules;
pub mod sandbox;
pub mod session;
pub mod sessions;
pub mod split;
pub mod subprocess;
pub mod tools;
pub mod workspace;

pub use config::{Config, Endpoint, Limits, Mode};
pub use engine::Io;
pub use events::{Answer, Command, Event, RunResult, Stats, Status};
pub use interrupt::Interrupt;
pub use session::{Handle, Session, Shared, spawn};
