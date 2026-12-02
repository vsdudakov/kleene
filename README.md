# Kleene

Kleene is a terminal coding agent for small local models. It talks to an
OpenAI-compatible endpoint (Inkling 2 Mini by default) and looks and works
like Claude Code: a chat, tools, permissions, background agents, sessions,
memory, slash commands, MCP.

What makes it work with a small model is the harness. A run is a **flow** —
states and rules in TOML — and the harness does what a small model is slow or
unreliable at: it runs the check, gathers the code a failure points at,
re-runs the check after every edit, undoes an edit that made things worse,
splits independent failures into parallel units, and decides when to stop.
The model gets one narrow job per call.

## Development status

The subprocess architecture is under active implementation. The opt-in
`fix-pipeline` has typed artifact contracts, recoverable snapshots, checked
execution and language adapters. It has not yet passed the comparative P0
acceptance gates; the original `fix` remains available. The subprocess catalog
is the accepted target architecture; its speed and cost are being improved on
development tasks before final evaluation. The `task` flow routes requests through a typed
subprocess FSM; `task-plan` previews its template. Optional per-subprocess adapters
have an extension interface and use local implementations by default; external
Codex/Claude CLI adapters are not included yet. See [TASKS.md](TASKS.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

Local benchmark logs, snapshots and raw results are excluded from version control.

## Why the name

`(k)*` — the Kleene star: zero or more repetitions. An agent is a loop of
small steps repeated until the check passes, and the flows it runs are state
machines, Kleene's subject. The k with a star is the logo in the header.

## Running it

```sh
cargo build --release
export KLEENE_BASE_URL=http://127.0.0.1:18000/v1   # default
export KLEENE_MODEL=inkling-2-mini                 # default
target/release/kleene                     # the chat, in the current directory
target/release/kleene fix --check "cargo test -q" "the tea price is wrong"
target/release/kleene review              # review the uncommitted changes
target/release/kleene run --flow work --json "add a --verbose flag"
target/release/kleene run --flow task-plan "Fix the tax calculation"
target/release/kleene run --flow task --check "cargo test -q" "Fix the tax calculation"
target/release/kleene run --flow task-commit --check "cargo test -q" "Fix the tax calculation"
target/release/kleene run --flow recover-commit "task-ID-from-the-interrupted-run"
target/release/kleene --help
```

`SLM_BASE_URL` and `SLM_MODEL` are still read when the new names are not set.
Kleene keeps its memory, run logs and sessions in `<project>/.kleene/` (add it
to `.gitignore`) and its own settings in `~/.config/kleene/`; folders left by
`slm`, its earlier name, are moved there on the first start.

The terminal checks the model connection at startup without blocking input.
If the server or SSH tunnel is unavailable, it shows the endpoint and an error;
completion requests fail without silently retrying for ten minutes. Reconnect
the server or tunnel, then retry the request (`/model` checks the connection again).

Large pasted text is displayed as `[Pasted text · N lines]` in the input and
submitted message; the model receives the full text. Ctrl+P expands pasted text
for editing. Escape closes completions without erasing the draft, and Ctrl+R
shows the latest reasoning and toggles full reasoning for subsequent replies.

Ordinary messages and `kleene run` use `auto`: a short model call selects one of
`chat`, `work`, `explore`, `review`, `audit`, or `fix` from a closed schema. The
classifier receives the original request in any language and recent conversation
for follow-ups. Its choice is validated before execution; an invalid answer gets
one format-repair attempt, then a clear error. The selected flow and classification
usage are shown. Explicit slash commands and `--flow` bypass classification.

Questions about a previous result use the saved conversation. An automatically
selected `chat` turn has no tools and cannot restart a review or edit files.
Repeating a review requires a request to do so. If a model exhausts its output
budget without a complete answer, Kleene makes one recovery attempt without
further reasoning. A still-empty or cut-off response stops as incomplete; it is
never reported as a successful review.

The working project is the directory shown in the header. If classification names
another known sibling repository, Kleene asks you to select that root instead of
silently reviewing the wrong project. To review another repository directly:

```sh
kleene --root ~/Projects/underdy review
```

## Continuous integration

The Rust toolchain is pinned in `rust-toolchain.toml` for reproducible lint results.
PRs and pushes to main run formatting, Clippy, workspace tests on Linux and
macOS, workflow lint, and benchmark fixture validation without a model.
The manual **Bench** workflow also runs model measurements and paired comparisons;
see [benchmark CI setup](bench/README.md#github-actions).

## History

Kleene began as `slm`, after a Python prototype of its fix loop (now removed).

## In this repository

- `crates/kleene-core` — the engine: flows, tools, model client, memory, agents; no terminal, no environment.
- `crates/kleene` — the `kleene` binary: CLI, terminal UI, headless and JSON output.
- `crates/kleene-bench` — `kleene-bench`, benchmarks of coding agents on synthetic suites with hidden grading (`bench/README.md`).
- `ARCHITECTURE.md` — how it is built; `TASKS.md` — what is done, what is next, and the decisions.
