# 0001: The engine owns workflow execution

Status: accepted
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

Implementation: [flows](../../crates/kleene-core/src/flow/mod.rs),
[engine](../../crates/kleene-core/src/engine/mod.rs),
[flow tests](../../crates/kleene-core/tests/flows.rs),
[pipeline tests](../../crates/kleene-core/tests/pipeline.rs).

## Consequences

Flow transitions and failure behavior can be tested without a model server.
Adding a new capability may require a typed fact, step, or artifact instead of
another instruction in a prompt. Scripted tests verify those mechanics; model
quality still needs the measurements described in [ADR 0006](0006-quality-is-measured-on-isolated-inputs.md).
