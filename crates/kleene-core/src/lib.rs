//! `kleene-core`: kleene's agent (ADR 0003).
//!
//! What it is, from the bottom up. Each layer uses only the layers above it in this list:
//!
//! 1. Foundations
//!    - [`interrupt`]: the flag a person raises to stop the work (Esc, Ctrl+C).
//!    - [`process`]: running a program with a timeout and an interrupt.
//!    - [`budget`]: what text costs in tokens, and cutting a tool's output to fit.
//!    - [`sandbox`]: running a command that may only read.
//!    - [`hooks`]: the person's own commands run before a tool.
//!    - [`paths`]: whether a path a model names is inside the project.
//! 2. [`model`]: asking a model: Claude Code, Codex, or an OpenAI-compatible endpoint.
//! 3. [`tools`]: what the agent can do, each tool an object of the one interface [`tools::Tool`].
//!    [`touched`]: the files they changed, as they were before.
//! 4. [`events`]: the words between the core and a frontend; [`frontend`]: what the core needs of one.
//! 5. [`gate`]: whether a tool call may run.
//! 6. [`mcp`]: the tools of other programs (the person's servers, the browser, the artist's tools).
//! 7. [`conversation`]: the messages of one conversation; [`agent`]: the loop of one turn; [`limits`]: the most
//!    model calls and dollars a run with nobody at it may take.
//! 8. [`agents`]: agents in parallel, in the background; [`background`]: what the person sends there.
//! 9. [`chat`]: one conversation of the person's with the main agent; [`session`]: a chat on a thread of its
//!    own, driven by [`events::Command`]s, as a frontend that waits for nothing uses it.
//!
//! The core knows no terminal: a frontend (the terminal, the headless JSON, the voice, the bench) sends it
//! commands and shows its events.

pub mod agent;

/// The person's home folder: `HOME`, else Windows' `USERPROFILE` (Windows sets no `HOME`, and kleene's folder was
/// taken relative to wherever it was started).
pub fn home() -> Option<std::ffi::OsString> {
    ["HOME", "USERPROFILE"].into_iter().filter_map(std::env::var_os).find(|v| !v.is_empty())
}
pub mod agents;
pub mod background;
pub mod budget;
pub mod chat;
pub mod conversation;
pub mod events;
pub mod flows;
pub mod frontend;
pub mod gate;
pub mod hooks;
pub mod instructions;
pub mod interrupt;
pub mod limits;
pub mod mcp;
pub mod memory;
pub mod model;
pub mod own_files;
pub mod paths;
pub mod process;
pub mod proof;
pub mod sandbox;
pub mod session;
pub mod sessions;
pub mod settings_files;
pub mod skills;
pub mod subagents;
pub mod tools;
pub mod touched;
pub mod trouble;

pub use interrupt::Interrupt;

/// The example of the guide to embedding, compiled as a test.
#[cfg(doctest)]
#[doc = include_str!("../../../docs/guides/embedding.md")]
struct EmbeddingGuide;
