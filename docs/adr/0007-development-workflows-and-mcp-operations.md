# Development workflows and MCP operations

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-03

## Context

The previous public catalog mixed generic work, exploratory flows, independent
repair loops and task templates. An existing-code review could be mistaken for
an empty branch diff, and discovery could repeatedly read overlapping ranges
without ever handing control to review. Git publication also had a separate local
commit/recovery implementation. The requested replacement needs a small command
surface, explicit iteration, reusable clients, and quality without token-cost caps.

## Decision

Expose review, spike, fix, implement, git and service, plus conversation. Remove
the retired workflow aliases, unused prompts, keyword task planner and local
commit/recovery subsystem. Keep the existing engine, graph planner, scoped agents,
artifact contracts and permission boundaries.

Fix and implement use a typed parent FSM: intake → implementation → verification
→ self-review → optional finding repair → verification. Current-port bindings carry
the newest receipt through loops. Mandatory stages and final snapshot identity are
checked by the host. An unchanged snapshot does not need duplicate verification
merely because a read-only self-review completed.

Spike and service use plan → observe → assess loops. Assessments cite observed
call IDs and exact response quotes; coverage and post-mutation reads are host
checks. Git and GitHub PR acquisition use configured MCP tools. PR review is
read-only and requires source tied to the PR revision. Local diff inspection still
reads the local Git repository. There is no service shell fallback.

Bound external calls and runaway model execution rather than aggregate token
spending or total wall-clock duration. Model calls are configurable, and individual
checks/tools retain timeouts. Discovery progresses by new paths; overlapping
reads of unchanged lines are not new evidence. Stalled discovery transitions to
scope finalization instead of continuing the review inside discovery.

Each model state declares a contract with inputs, action and required outputs.
The engine adds the current contract and actual available tools to each request,
including retries and sampled candidates, without persisting obsolete stage
instructions in history. Schemas, permission gates and transition rules enforce
execution; a prompt contract alone does not validate semantic correctness.

Flow rules have explicit priority: the first matching rule wins. Boundary tests
cover every built-in state's guard predicates, including counter thresholds, and
reject uncovered combinations or permanently shadowed rules. Typed subprocess
machines require exactly one edge per declared outcome, valid artifacts on every
incoming path and a path to termination from every state. Cancellation is checked
again after a subprocess returns, before accepting its output as completion.

Review now follows `scope → collect_context → analyze → validate`, with missing
evidence returning to the host collector. Analysis has no discovery tools. A
`Need` specifies one path or symbol, optional inclusive line bounds, and the
premise to verify. Legacy textual requests remain accepted. The collector checks
paths, resolves unique definitions (with a source fallback when the index is
empty), and fetches only missing ranges. Ambiguous definitions and unavailable
source produce explicit incomplete results rather than a speculative review.

Each collected excerpt records the normalized path, SHA-256 source revision,
line interval and exact history message carrying its text. Only retained messages
of the current revision count as available evidence. Collected source is pinned
through tool-history compaction; restoring or truncating history invalidates its
coverage. A repeated resolved request gets a source reference once; another
identical request with no new source stops with the unresolved premise.

Before analysis, the host supplies target source, local imports and parent-provided
dependencies. Literal HTTP route suffixes also locate candidate registration files
across client/server layers; these heuristic matches are context, not proof of a
binding. Dependencies that cannot fit are explicitly deferred. Complete target
source and the assigned diff must fit before inference starts; otherwise the run
requires a narrower/split scope. Oversized inputs never silently become clean
reviews. This preflight also applies to direct per-file fallback requests.

Change tasks without an explicit verification command now begin with a read-only
intake. It records concrete source paths, observable acceptance criteria, a
focused verification command and whether this is reproduction/repair or ordinary
maintenance/implementation. The default project test command is not accepted as
proof of the user's task merely because it is available. Translations and other
bulk maintenance use the implementation stage even when initially routed as fix.
Explicit checks remain mandatory and cannot be silently replaced. The selected
check persists through implementation, verification and finding repair.

Repair no longer forces an edit after three useful reads. Explicit blocked/stuck
outcomes stop without inventing an edit. Self-review uses the same source
collector as review before model inspection. Internal template wiring stays in
plan output and artifacts, rather than being printed on every ordinary run.

## Consequences

The runtime catalog and prompts correspond to actual execution paths. Adding a
service does not require a Git-like CLI adapter. A mutation timeout is ambiguous,
and reconciliation is required before another write. Missing client capabilities
and incomplete review coverage are visible failures, not empty success reports.

Evidence validation establishes provenance and phase completion; it cannot prove
that the model's hypothesis or coverage plan is semantically correct. Scripted
regressions cover mechanisms. Real-model measurements remain separate under ADR
0006. The former subprocess catalog design is historical and superseded by this
public execution surface.

Implementation: `session/task.rs`, `subprocess/machine.rs`, `tools/builtin/workflow.rs`,
`tools/observations.rs`, `mcp/client.rs`, and the active files in `flows/`.
