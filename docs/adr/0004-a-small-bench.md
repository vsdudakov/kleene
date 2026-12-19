# 0004: A small bench: run, pair, validate

Status: accepted
Date: 2026-12-14

## Context

What the bench has to measure is kleene against another version of itself, or against OpenCode, Claude Code or
Codex, on the same tasks and model. That needs only a paired run: no gates over protected sets, no staging protocol
for publishing results.

Two faults a bench must not have. A run of an agent under a dropped endpoint tunnel must not be graded as the
agent's failure. And runs at once must not share a Cargo target, or they wait on its lock and read each other's
builds.

## Decision

- Three commands. `run <suite> --agent A`; `pair <suite> --a A --b B`, both agents' runs shuffled together in one
  session and compared task by task, with a 95% interval from resampling tasks; `validate <suite>`, its tasks
  checked at once.
- Three suites: `smoke` (13 quick tasks of dev and art, a pair in about five minutes), `dev` (97, a developer's
  requests), `art` (32, an artist's work). The tasks are in `bench/tasks`, each once.
- A change is accepted with `pair` against the version before it, at the same model and `--parallel`: no task
  lost, and the difference's interval not below zero.
- One results file per run: the conditions, then a record per run written as it ends, and a markdown table.
- Every agent's runs are judged alike: the endpoint is asked before and after each run, and a run it failed under
  is started again and, if lost every time, not measured. Each run builds into a Cargo target of its own.
- The tunnel is the person's to keep up; the bench waits for the endpoint and says so.

## Consequences

- About 2,700 lines of Rust. A task that fails one run in five can pass a two-run pair: a change that touches a
  task is paired on it with more runs (`--only`, `--runs`).
