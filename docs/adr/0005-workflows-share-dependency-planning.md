# 0005: Workflows share dependency planning

Status: proposed
Date: 2026-12-02

## Context

A diff can change few lines but require a large amount of source to understand.
The current review splitter first counts changed lines and then asks whether the
diff itself fits one call. A real review of 277 changed lines across ten files
remained sequential, repeatedly exhausted its analysis allowance, and did not
produce a report. A simple file-count or line-count threshold misses this case.

Review, implementation, repair, and investigation all need bounded work units,
dependency information, resource limits, and a final result. Separate schedulers
would duplicate these rules and could disagree about cancellation or ownership.

## Decision

Introduce a common dependency planner and executor, with flow-specific ways to
describe work and accept its result. This is the target design, not a description
of capabilities already implemented.

1. Build a graph from the files and symbols a task touches, their dependencies,
   callers, and shared contracts. Preserve edge provenance and uncertainty.
   Estimate work using relevant context as well as changed lines. A graph can
   contain shared dependencies and cycles; it is not assumed to be a tree.
2. A work unit declares its goal, flow, immutable input baseline, read context,
   write scope, dependencies, acceptance checks, and resource allowance. The
   planner validates these declarations before execution.
3. Read-only units may overlap in context. Give each review branch its actual
   portion of the original diff and the contracts crossing its boundary.
   A copied working tree must not turn every existing file into a new addition.
4. Changing units run in isolated copies. Intersecting write scopes and dependency
   cycles are combined or ordered; independent units may run concurrently.
   A dependent writer must see accepted predecessor changes, not a stale sibling
   snapshot. Unknown coupling falls back to a conservative plan.
5. Apply one shared concurrency and resource policy. Split output allowances
   according to work size rather than multiplying a full-task budget by the
   worker count. Cancellation reaches every child; usage and waiting are counted.
6. Each flow owns final acceptance. Review reconciles candidates, checks boundaries,
   and removes duplicates. Changing flows verify the combined result before
   publishing it. An unfinished child cannot silently disappear from a successful
   parent result.
7. The terminal, ordinary headless commands, JSON mode, and benchmark use the same
   executor. Transport choice must not silently disable parallel execution.

The current starting points are [split units](../../crates/kleene-core/src/split.rs),
[split/merge harness](../../crates/kleene-core/src/engine/harness/split.rs),
[agent supervision](../../crates/kleene-core/src/agents.rs), and
[isolated branches](../../crates/kleene-core/src/session/isolated.rs).

## Consequences

Work is distributed by structure and cost, while each flow retains its meaning
of success. Shared context and a final boundary check cost tokens. Parallel calls
can contend on a single model server, so more workers need not reduce latency.
Index omissions, dynamic dispatch, generated code, and configuration links remain
sources of uncertainty; the graph is evidence, not proof of independence.

Acceptance requires deterministic coverage of cycles, overlapping writes, shared
reads, missing edges, cancellation, incomplete children, immutable review input,
and final verification. Model-backed runs must retain all existing benchmark
passes and complete the frozen real review with independently confirmed findings.
Record concurrency, total time, latency distribution, calls, and tokens. Do not
relax quality expectations to demonstrate a speedup.
