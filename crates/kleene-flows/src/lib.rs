//! `kleene-core`: a flow engine for small local coding models.
//!
//! Build a [`Session`] from a [`Config`] (and tool providers of your own),
//! then either call [`Session::run`] with an [`Io`] of yours, or [`spawn`] it
//! and drive it with [`Command`]s while reading [`Event`]s. A run ends with a
//! [`RunResult`] whose [`report`](RunResult::report) ends with `Outcome: <word>`.
//! The core knows no terminal, and takes its settings from the [`Config`],
//! not from the environment. What it does read of the environment is this:
//!
//! - `KLEENE_BLENDER`, `KLEENE_UNITY`, `KLEENE_IMAGEGEN`: the program of an
//!   artist's tool ([`art`]). Each comes before the settings' `tools.*`;
//!   `KLEENE_BLENDER` so also comes before a `blender` found on `PATH`.
//! - `PATH`: searched for `blender` when nothing names it.
//! - `HOME`: where the program that cuts a subject out of a picture is built
//!   and cached (`~/.cache/kleene/art`, macOS).
//! - `AST_INDEX_CACHE_DIR`: when set, the code index keeps its cache there
//!   ([`code_index`]); an isolated copy of a project never uses it.
//! - `CARGO_TARGET_DIR`: where a Rust probe looks for a built library
//!   ([`languages`]).
//! - Any variable a setting of an MCP server names as `$NAME` or `${NAME}`
//!   ([`mcp`]), so that a token is named in the file and never written in it.

pub mod agents;
pub mod art;
pub mod artifacts;
pub mod authority;
pub mod bench;
pub mod budget;
pub mod checks;
pub mod code_index;
pub mod commands;
pub mod config;
pub mod conversation;
pub mod effects;
pub mod engine;
pub mod events;
pub mod flow;
pub mod frontend;
pub mod gate;
pub mod hooks;
pub mod instructions;
pub mod interrupt;
pub mod languages;
pub mod leases;
pub mod mcp;
pub mod memory;
pub mod model;
pub mod outward;
pub mod process;
pub mod project;
pub mod publication;
pub mod rules;
pub mod sandbox;
pub mod serve;
pub mod session;
pub mod sessions;
pub mod split;
pub mod subprocess;
pub mod tools;
pub mod workspace;

pub use config::{Config, Endpoint, Limits, Mode};
pub use engine::Io;
pub use events::{Answer, Command, Event, RunResult, Stats, Status, StopKind};
pub use interrupt::Interrupt;
pub use session::{Handle, Session, Shared, spawn};
