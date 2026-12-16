# Implementation reference

How kleene works now is in [docs/architecture.md](docs/architecture.md); why, in
[the ADR index](docs/adr/README.md) (the current shape: [ADR 0013](docs/adr/0013-a-simple-agent-core-and-workflows-apart.md)
and [ADR 0014](docs/adr/0014-no-workflows-the-agent-alone.md)).

## Source map

| Location | Responsibility |
| --- | --- |
| `crates/kleene/src/main.rs`, `settings.rs` | The command line; the only place that reads the environment and the settings files |
| `crates/kleene/src/ui/` | The terminal: input, slash commands, the main agent's and the background agents' views |
| `crates/kleene/src/headless.rs`, `render.rs` | `kleene run`: events as text or JSON lines |
| `crates/kleene/src/voice/` | Hearing (Parakeet, or macOS itself), speaking, the spoken turn |
| `crates/kleene/src/browser.rs` | `kleene browser mcp`: Chrome, through the extension |
| `crates/kleene/src/commands.rs` | The person's own commands (`.kleene/commands/<name>.md`) |
| `crates/kleene-core/src/chat.rs`, `session.rs` | One conversation with the main agent; on a thread of its own, driven by commands |
| `crates/kleene-core/src/agent.rs`, `conversation.rs` | The loop of one turn; its messages |
| `crates/kleene-core/src/agents.rs` | Agents in the background (four at once) |
| `crates/kleene-core/src/tools/` | `read`, `edit`, `write`, `glob`, `grep`, `shell`, `todo`, `remember`, `recall`, `fetch`, `present_plan` |
| `crates/kleene-core/src/skills.rs`, `subagents.rs`, `flows.rs` | Skills, agents and flows of one's own |
| `crates/kleene-core/src/gate/` | Rules, hooks, modes, publications, refusals for the turn |
| `crates/kleene-core/src/mcp/` | The MCP client: servers, tools, elicitation answered by the person |
| `crates/kleene-core/src/model/` | Claude Code, Codex, OpenAI-compatible endpoints; pictures |
| `crates/kleene-core/src/memory.rs`, `memory/notes.rs` | The memory blocks, the person's and the project's; the project's notes |
| `crates/kleene-core/prompts/agent.md` | The agent's instructions |
| `crates/kleene-art/` | `kleene art mcp`: an artist's tools |
| `crates/kleene-bench/`, `bench/` | Measurements on isolated fixtures |

## Extending

- A model implements `model::Model`.
- A tool implements `tools::Tool`; its `Spec` says its effect (observe, change, execute), which the gate judges.
- A frontend implements `frontend::Frontend`, or drives a session (`session::spawn`, a `Handle`) with `events::Command`s and shows
  its `events::Event`s.
- A capability of another program is an MCP server, the person's (`mcp` in `settings.json`) or kleene's own.

A new behaviour comes as a tool or a rule of the prompt, measured on the bench against a reference (ADR 0014),
never as a second engine.

## Tests

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and
`cargo test --workspace --locked` are the repository checks. Scripted models test the loop, the gate, rewind,
background agents and MCP; whether a real model does the work well is measured on the bench, never inferred
from a scripted one.
