# 0005: Workflows share dependency planning

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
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

Use a common dependency planner and executor, with flow-specific ways to describe
work and accept its result. The model proposes semantic responsibilities; code
validates the proposal against a bounded source graph and explicit access scopes.
The graph supplies evidence and constraints, not the meaning of the task.

1. Build a graph from the files and symbols a task touches, their dependencies,
   callers, and shared contracts. Preserve edge provenance and uncertainty.
   Estimate work using relevant context as well as changed lines. A graph can
   contain shared dependencies and cycles; it is not assumed to be a tree.
2. A work unit declares its goal, flow, immutable input baseline, read context,
   write scope, dependencies, acceptance checks, and resource allowance. The
   planner validates these declarations before execution.
   Review requests one closed-schema proposal containing at most four goals,
   files and dependencies. Work and exploration provide their semantic plans to
   the same validator. The engine checks coverage, resolves scopes, adds shared
   context, and combines dependent units; it never executes a model plan verbatim.
3. Read-only units may overlap in context. Give each review branch its actual
   portion of the original diff and the contracts crossing its boundary.
   A copied working tree must not turn every existing file into a new addition.
4. Changing units run in isolated copies. Intersecting write scopes and dependency
   cycles are combined or ordered; independent units may run concurrently.
   A dependent writer must see accepted predecessor changes, not a stale sibling
   snapshot. Unknown coupling falls back to a conservative plan.
5. Apply one shared concurrency policy. Each branch inherits its flow's bounded
   output allowance so it can complete its own analysis. Cancellation reaches
   every child; total usage and waiting are counted.
6. Each flow owns final acceptance. Review reconciles candidates, checks boundaries,
   and removes duplicates. Changing flows verify the combined result before
   publishing it. An unfinished child cannot silently disappear from a successful
   parent result.
7. The terminal, ordinary headless commands, JSON mode, and benchmark use the same
   executor. Transport choice must not silently disable parallel execution.

## Implementation and acceptance

The first implementation supports review, work, fix and explore. Dependencies
between writers are combined, including cycles; there is no scheduler that runs
a dependent writer against an earlier sibling's patch. Unresolved symbol links
keep writers together. Read-only units can share source. This conservative policy
avoids treating missing index edges as proof of independence.

Review branches carry parsed original hunks independently of private Git
metadata. Semantic goals are refined into groups of original hunks that touch
the same functions. Keep these groups separate rather than packing them back
into a fixed number of large branches. Plans with more than 64 parts fall back
to sequential handling; the shared concurrency cap bounds active workers.
Each part receives its own changed definitions and changed helper candidates matched by call
name. Read-only context can include ambiguous namesakes; this is not proof of
a resolved edge and never grants write independence. Precise evidence requests
resolve missing context.

Bounded review parts use `low` analysis; an unsplit review retains `max`.
Each part inherits the full allowance of 32,768 output tokens within a
65,536-token context, followed by at most
one 8,192-token finalization attempt at `none` effort if needed. An earlier shared
pool limited eight branches to 4,096 tokens each and repeatedly cut off valid
analysis. The larger per-branch allowance increases worst-case total cost; it
is a ceiling, not a requirement to consume all tokens. Review branches have a
60-minute wall-clock allowance for analysis, evidence retrieval and finalization;
parent cancellation or an earlier parent deadline still takes precedence. Other
isolated flows retain their ten-minute limit. Expiry is reported as incomplete,
not as a model connection failure.
The report validator reasons at `low` with automatic tool selection; forcing a
tool call can suppress reasoning on compatible servers. A separate `none`
attempt repairs only the schema when needed. An explicitly empty, completed
draft cannot acquire invented candidates during report formatting.
Findings preferably identify one to five source lines by range; the engine copies
the actual source instead of requiring the model to quote and escape it in JSON.
It also accepts ranges up to 60 lines, matching quoted excerpts: every line must
exist and have been shown, and only then is the citation shortened. Formatting a
longer valid conditional must not discard an otherwise supported finding.
A child that identifies a candidate in a shared original hunk forwards it as
unverified evidence to the parent. It does not publish that candidate as its own
finding, drop it, or repeatedly retry merely because a sibling owns the hunk.
The parent must verify these candidates along with the child reports against
the full original diff. Code outside both the assigned and shared original hunks
still fails the scope check.
While branches run, the parent gathers context for final report validation. A failed
or cancelled branch prevents successful parent completion. The JSON transport
wraps child events with agent IDs and reserves the outer completion for the root;
the benchmark includes child usage in task cost.

The proposal remains open until the model-backed quality gates below pass.

The current starting points are [split units](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/split.rs),
[split/merge harness](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/engine/harness/split.rs),
[agent supervision](../../crates/kleene-core/src/agents.rs), and
[isolated branches](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/session/isolated.rs).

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
