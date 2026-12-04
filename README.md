# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

A terminal coding agent and embeddable Rust workflow engine for local language models.

Kleene connects to an OpenAI-compatible model server. Explicit workflows gather
code, propose changes, run checks, review findings, and decide when work is
complete. The model proposes actions; the engine controls tools, permissions,
verification, and stopping conditions.

**Status:** early development, version 0.1. Model weights and inference servers
are not bundled. Typed task and repair pipelines are experimental and have not
passed the project's comparative benchmark acceptance gates. See [TASKS.md](TASKS.md).

[Quick start](#quick-start) · [Workflows](#workflows) ·
[Architecture and flow diagrams](docs/architecture.md) ·
[Architecture decisions](docs/adr/README.md) ·
[Contributing](CONTRIBUTING.md) · [Benchmarks](bench/README.md)

## Features

- Interactive terminal, headless commands, and JSON events.
- Model-based workflow selection from the original request and recent conversation.
- Code navigation, edits, shell commands, checks, and MCP tools.
- Review reports separated from private drafts and checked against source citations.
- Reasoning effort chosen per stage and displayed live in the terminal.
- Sessions, project memory, permissions, background agents, and isolated work units.
- An embeddable core with replaceable models, tools, indexes, and event consumers.

## Quick start

Requirements: Git, [Rust via rustup](https://rustup.rs/), and an OpenAI-compatible
server with streaming chat completions and tool calling. Rustup uses the toolchain
pinned in [rust-toolchain.toml](rust-toolchain.toml). CI runs on Linux and macOS.

```sh
git clone https://github.com/vsdudakov/kleene.git
cd kleene
cargo install --path crates/kleene --locked

export KLEENE_BASE_URL=http://127.0.0.1:18000/v1
export KLEENE_MODEL=inkling-2-mini

cd /path/to/your/project
kleene
```

These endpoint and model values are also the defaults. For a remote server,
establish its SSH tunnel first. The terminal checks connectivity and displays
an error when the endpoint is unavailable.

To update, run in the Kleene checkout, then restart open Kleene sessions:

```sh
git pull --ff-only origin main
cargo install --path crates/kleene --locked --force
```

## Usage

```sh
kleene                                       # interactive, current project
kleene --root /path/to/project review         # uncommitted changes, else branch diff
kleene fix --check 'cargo test -q' 'Fix the tax calculation'
kleene run 'Explain how authentication works' # automatic workflow selection
kleene implement --check 'cargo test -q' 'Add a --verbose flag'
kleene run --flow review --json 'Review these changes'
kleene run 'Explain the pricing code' --then 'Now fix the rounding there'  # one session, two turns
kleene spike 'Find why import loses board settings'
kleene git 'Commit the requested changes'
kleene service 'Get recent error logs for the staging API'
kleene --help
```

Ordinary messages use `auto`. The model selects from a closed workflow schema;
Kleene validates the choice before execution. This is not keyword routing.
Explicit `/review`, `kleene review`, and `--flow` bypass selection. Questions
about a previous result are answered from conversation without tools.

### Terminal controls

| Control | Action |
| --- | --- |
| `/help`, `?` | Commands and shortcuts |
| Shift+Tab | Change permission mode |
| Ctrl+R | Show latest reasoning; toggle expanded reasoning |
| Ctrl+P | Expand a collapsed paste for editing |
| Escape | Dismiss completion or interrupt the run |
| `/resume`, `/rewind` | Resume a session or inspect previous turns |
| `/effort max` | Set default effort; flow stages may override it |
| `/model` | List models and check connectivity |

Large pastes appear as `[Pasted text · N lines]`; the model receives the full text.
The footer shows the actual effort of the agent being viewed and returns to the
configured default when its run ends.

## Workflows

| Automatic choice | Purpose |
| --- | --- |
| `chat` | Answer or clarify from conversation; no tools in automatic mode |
| `review` | Review a local diff, GitHub PR, or described existing behavior |
| `spike` | Investigate a bug or explain code using evidence and private experiments |
| `fix` | Reproduce, repair, verify, self-review, and repair remaining findings |
| `implement` | Plan, implement with agents when useful, verify, and self-review |
| `git` | Perform the requested Git operation through configured MCP clients |
| `service` | Query or operate other configured MCP services |

The same names are terminal commands (`/review`, `/spike`, `/fix`, `/implement`,
`/git`, `/service`) and headless subcommands. `/review <description>` reviews
existing logic even with no diff; `/review --base main` selects changes.
`kleene mcp` serves Kleene's own tools; it does not run an MCP client request.
The internal `self-review` stage is used by development tasks. Old workflow
aliases and local commit/recovery entrypoints have been removed.

```mermaid
flowchart LR
    Input[User request] --> Auto{Automatic?}
    Auto -->|yes| Classifier[Model selects flow]
    Auto -->|explicit command| Flow[Workflow engine]
    Classifier --> Validate[Validate selection]
    Validate --> Flow
    Flow --> Model[Model proposes answer or action]
    Model --> Gate[Permissions and validation]
    Gate --> Tools[Tools and checks]
    Tools --> Flow
    Flow --> Result[Done, incomplete, failed, or interrupted]
```

## Configuration

| Setting | Location or value |
| --- | --- |
| Endpoint | `KLEENE_BASE_URL` |
| Model | `KLEENE_MODEL` |
| User settings | `~/.config/kleene/settings.json` |
| Project settings | `<project>/.kleene/settings.json` |
| Custom flows | `<project>/.kleene/flows/`, then `~/.config/kleene/flows/` |
| Project state | `<project>/.kleene/`: logs, sessions, memory, snapshots |
| Extra settings file | `KLEENE_SETTINGS`, read after the user's and before the project's |
| Model profile | `{"models": {"<model>": {"temperature": 0.7, "structured_output": true}}}` in a settings file |

Add `.kleene/` to your project's `.gitignore`. Requests and relevant repository
context go to the endpoint you configure. `SLM_BASE_URL` and `SLM_MODEL` remain
fallback names when the new variables are unset.

The effort names `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, and `max`
are passed directly as `reasoning_effort`. Model-server support varies; Kleene
does not silently replace a rejected level.

| Stage | Default effort |
| --- | --- |
| Workflow selection, conversational answer | `none` |
| Work plan | `medium` |
| Execution of a work plan | `none` |
| Diagnosis after a failed work check/action | `high` |
| Review analysis | `max`; bounded parallel parts use `low` |
| Verification of review findings | `low` with reasoning allowed; schema repair uses `none` |
| Initial fix attempt | `low`; failed check escalates to `high` |

Answers the engine reads as data (an implementation plan, a review's file
list, a change task's scope and check) are decoded to a JSON schema through
`response_format` when the step has no tools, and asked for once more in the
schema when a tool-using step answered in words the engine cannot read. Set
`structured_output` to `false` in the model's profile for a server without
schema decoding. The schema fixes an answer's form, not whether it is right.

Effort and output-token limits are separate. Truncated or empty answers cannot
complete a task. One recovery attempt may request a concise draft; a review
draft must still pass the report stage before becoming visible.

### MCP clients

Configure clients in either settings file. Tool names and argument schemas come
from the server, including all `tools/list` pages:

```json
{"mcp":{"git":{"command":"/path/to/your/git-mcp-server","args":[]}}}
```

The Git client must expose the operations you request and mark observational
tools with `readOnlyHint`. Other services use the same client mechanism. Kleene
has no Git CLI fallback for these service operations. PR review obtains its diff,
base/head identifiers and source through MCP; local diff inspection still reads
the local Git repository.

### Execution limits

There is no aggregate token-spending ceiling or whole-task/agent wall-clock
deadline. Context size and each response limit still respect the model window.
`--max-model-calls` (128 by default) bounds runaway work. `--tool-timeout` (120
seconds) bounds individual shell/MCP calls; `--check-timeout` (900 seconds) bounds
individual checks. All three accept positive values.

Repeated source ranges at the same revision do not count as progress. Discovery
hands off to review when it stops finding files, rather than repeatedly reading
the implementation. A timed-out mutation has unknown effect and must be
reconciled by reading service state before another write.

## Rust library

The core is in [`crates/kleene-core`](crates/kleene-core). To embed a local checkout:

```toml
[dependencies]
kleene-core = { path = "../kleene/crates/kleene-core" }
```

```rust
use kleene_core::{Config, Interrupt, Io, RunResult, Session};

fn review(config: Config, io: &mut dyn Io) -> RunResult {
    let mut session = Session::new(config, Vec::new());
    session.run("review", "Review the changes", io, &Interrupt::default())
}
```

The host supplies `Config` and handles `Io` events and permission requests.
`Session::with_parts` accepts a custom model, index, and tool providers.
See the [architecture guide](docs/architecture.md) and
[embedding reference](ARCHITECTURE.md#embedding).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Workspace tests use scripted models and need no inference server. Model-backed
benchmarks are separate; see [bench/README.md](bench/README.md).
Contribution and validation guidance is in [CONTRIBUTING.md](CONTRIBUTING.md).

| Directory | Responsibility |
| --- | --- |
| `crates/kleene` | CLI, terminal, headless and JSON output |
| `crates/kleene-core` | Sessions, flows, model client, tools and verification |
| `crates/kleene-bench` | Benchmark runner and evaluation |
| `docs/` | Architecture guide and research notes |
| `bench/` | Benchmark suites and tooling |

## License

Licensed under the [Apache License, Version 2.0](LICENSE).

The name comes from the Kleene star: small steps repeated until a stopping
condition is met. The project was previously named `slm`.
