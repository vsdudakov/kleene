# Development workflows and MCP operations

Status: accepted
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
