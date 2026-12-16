# 0001: The engine owns workflow execution

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-02

## Context

A small model can repeatedly inspect the same files, mistake a successful command
for a completed task, or claim success after an unchecked edit. Prompts alone do
not provide execution boundaries. This record documents the existing design.

## Decision

Flows are compiled TOML state machines. A state runs a model step, a deterministic
harness step, a question, or a hand-off. Ordered rules choose the next state from
facts recorded by the engine. Invalid states, facts, and tool names are rejected
when the flow is loaded.

The model proposes actions. The engine owns offered tools, permissions, protected
files, execution, checks, rollback, budgets, cancellation, and terminal status.
An outcome word in model prose cannot replace the required evidence. Incomplete,
failed, and interrupted runs remain distinguishable from successful runs.

Keep model transport and tool implementations behind the core's interfaces. The
CLI, terminal UI, and benchmark consume the same events and results. Typed task
pipelines build on these boundaries and retain their explicit acceptance rules;
their presence does not make experimental acceptance gates passed.

Implementation: [flows](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/flow/mod.rs),
[engine](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/engine/mod.rs),
[flow tests](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/tests/flows.rs),
[pipeline tests](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/tests/pipeline.rs).

## Consequences

Flow transitions and failure behavior can be tested without a model server.
Adding a new capability may require a typed fact, step, or artifact instead of
another instruction in a prompt. Scripted tests verify those mechanics; model
quality still needs the measurements described in [ADR 0006](0006-quality-is-measured-on-isolated-inputs.md).

## Addendum: 2026-12-03 — bounded range reads

The read tool advertises `start` (1-based first line) and `count` (number of
lines), while retaining `end` as an inclusive last line for compatibility.
Repeated model calls used `end` as a count, then abandoned the intended region
after receiving a reversed-range error.

For the impossible absolute range `end < start`, the reader interprets the
positive `end` as a count, preserves `start`, and tells both the model and the
user how the range was interpreted. Valid absolute ranges retain their meaning.
Supplying both `count` and `end` is rejected. Invalid numeric arguments do not
silently become whole-file reads. All ranges obey the file and line limits and
stop at EOF; arithmetic cannot wrap. The actual range precedes the source in
the tool result, including when it reaches EOF.

This is a bounded read-only compatibility rule, not a general repair of model
intent. Ambiguous but valid absolute ranges are not reinterpreted. Regression
tests cover the reported 190/80 and 330/120 calls through the ordinary tool path.
