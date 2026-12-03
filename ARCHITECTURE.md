# Implementation reference

The current process diagrams and completion rules are in
[docs/architecture.md](docs/architecture.md). Decisions and retired designs are
recorded in [the ADR index](docs/adr/README.md).

## Source map

| Location | Responsibility |
| --- | --- |
| `crates/kleene/src/main.rs`, `settings.rs` | CLI, configuration and environment |
| `crates/kleene/src/ui/` | Terminal rendering, input, commands, agent views |
| `crates/kleene/src/headless.rs` | Text/JSON event consumers |
| `crates/kleene-core/src/session/` | Routing, history, task coordinator and isolated units |
| `crates/kleene-core/src/flow/` | TOML compilation, ordered rules, facts, stage policy |
| `crates/kleene-core/src/subprocess/` | Artifact contracts, composable FSMs and executor adapters |
| `crates/kleene-core/src/engine/` | Model/harness steps, gates, checks, review finalization |
| `crates/kleene-core/src/artifacts/` | Snapshots, checks, findings, receipts and journals |
| `crates/kleene-core/src/tools/` | Offered schemas, provider dispatch, source coverage and experiments |
| `crates/kleene-core/src/mcp/` | MCP stdio client and Kleene's MCP server |
| `crates/kleene-core/src/split/`, `agents.rs` | Dependency planning and agent supervision |
| `crates/kleene-core/src/workspace/` | Private copies, scoped patches, publication conflicts |
| `crates/kleene-core/src/model/` | Model abstraction, HTTP/stream parsing, profiles and call budgets |
| `crates/kleene-core/src/process/` | Process groups, cancellation, deadlines and literal probes |
| `crates/kleene-bench/` | Measurements on isolated fixtures |

## Extending the system

A model implements `Model`; a source index implements `CodeIndex`; a tool provider
implements `ToolProvider`; a frontend implements `Io`. Side effects stay behind
these boundaries. All frontends use the same events and permission gates.

New service clients belong in MCP configuration, not in workflow-specific shell
adapters. Tool schemas and effects are discovered from the client. The `service`
FSM verifies execution through actual responses; Git supplies the first concrete
process policy. Providers without read-only annotations cannot be used for remote
review or as independent postcondition readers.

Project TOML flows override built-ins through `Config.flow_dirs`. Compilation
rejects unknown tools/fragments, unreachable states and invalid transitions.
The public workflow surface is deliberately small: review, spike, fix, implement,
git, service and conversation. Internal stages are not compatibility aliases for
the retired catalog.

Typed templates can compose the development subprocesses. Bindings are
`input.port`, `state.port`, or `current.port`. `current` is replaced by each step's
actual output port set; omitted outputs do not survive from a previous iteration.
Compilation performs incoming-path intersection; execution validates types, trust
and snapshot identity again. `subprocess_backends` may bind registered adapters
without weakening those contracts.

## Evidence and state

The engine owns the journal and terminal status. A model's `Outcome: done` marker
cannot substitute for a passing check, structured review or observed service
postcondition. Review drafts remain private until finalization. Workflow results,
including incompleteness, are recorded in conversation for follow-up questions.

Source progress uses canonical paths, content revisions and merged line ranges.
Discovery measures new paths independently of code inspection. Compaction may
remove old text from the model window; a repeated read still returns its excerpt
but does not reset the progress guard. Edits invalidate coverage by content hash.

Source copies and patches preserve user changes. A writing agent cannot publish
outside its assigned scope. The parent validates the combined result and retains
accepted checks through every repair. A timed-out MCP write has unknown external
effect and requires reconciliation; no automatic retry is performed.

## Tests

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --
-D warnings`, and `cargo test --workspace --locked` are the repository checks.
Tests cover schema and snapshot contracts, tool gates, source-range loops, private
experiments, MCP pagination/timeouts/verification, parent repair cycles and report
provenance. Real-model success is measured separately, never inferred from a
scripted model returning the desired report.
