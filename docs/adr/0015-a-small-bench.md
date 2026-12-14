# 0015: A small bench: run, pair, validate

Status: accepted
Date: 2026-12-14

## Context

The bench had grown with the workflows it measured: eleven commands, three ways to judge a gate (`protect` and
`verdict` over a protected set, `gate` over totals, `pipeline-gate` over fixed P0 rules), reports in markdown and
HTML, a staging protocol for publishing results, twenty suites of which nine were picks of the others and three
copies of a fourth, a generator that rendered suites from a catalog, and a Python script that kept an SSH tunnel.
About 10,000 lines, 4,900 of them Rust. With the workflows gone (ADR 0014) most of it measured nothing that is
left, and what is left (kleene against another version of itself, or against OpenCode, Claude Code or Codex, on
the same tasks and model) needs only a paired run.

Two of its faults were found on the way. A run of OpenCode under a dropped tunnel was graded as the agent's
failure (`no_edit`, 0 model calls), because only kleene's own runner said when the endpoint failed. And the
`hard` tasks named one Cargo target for every run, so runs at once waited on its lock and read each other's
builds.

## Decision

- Three commands. `run <suite> --agent A`; `pair <suite> --a A --b B`, both agents' runs shuffled together in one
  session and compared task by task, with a 95% interval from resampling tasks; `validate <suite>`, its tasks
  checked at once.
- Three suites: `smoke` (13 quick tasks of dev and art, a pair in about five minutes), `dev` (97, a developer's requests), `art` (32, an
  artist's work). The tasks are in `bench/tasks`, each once.
- A change is accepted with `pair` against the version before it, at the same model and `--parallel`: no task
  lost, and the difference's interval not below zero. The protected set and its verdicts are gone.
- One results file per run: the conditions, then a record per run written as it ends, and a markdown table.
- Every agent's runs are judged alike: the endpoint is asked before and after each run, and a run it failed under
  is started again and, if lost every time, not measured. Each run builds into a Cargo target of its own.
- The tunnel is the person's to keep up; the bench waits for the endpoint and says so.

## Consequences

- About 2,700 lines of Rust; ADR 0012's gate (its three outcomes, re-checks to six runs, the history of failures)
  is no longer computed. A task that fails one run in five can pass a two-run pair: a change that touches a task
  is paired on it with more runs (`--only`, `--runs`).
- Results of the old bench are not read by the new one.
- Partly supersedes [0012](0012-one-agent-path-and-helpers-that-cannot-hurt.md) (its gate).
