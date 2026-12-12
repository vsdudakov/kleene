# Architecture and workflows

Kleene uses finite state machines to separate model proposals from execution,
evidence and acceptance. The terminal renders events; it does not infer success
from an assistant message. `done`, `stuck`, `failed` and `cancelled` remain distinct.

## Components

```mermaid
flowchart TD
    UI[CLI / terminal / embedding host] --> Session
    Session --> Router[Closed-schema model classifier]
    Router --> Workflow[Selected workflow]
    Session -->|explicit command| Workflow
    Workflow --> Task[Typed development coordinator]
    Workflow --> Engine[TOML state machine]
    Task --> Engine
    Engine --> Gate[Tools and permission gate]
    Gate --> Builtin[Source / edits / checks / experiments]
    Gate --> MCP[Configured MCP clients]
    Engine --> Agents[Scoped agents and isolated write units]
    Agents --> Merge[Conflict and scope validation]
    Merge --> Verify[Parent checks]
    Task --> Journal[Snapshot-bound task artifacts]
    Engine --> Report[Validated report / evidence]
    Report --> History[Final result and status for follow-up]
```

`kleene-core` receives `Config`, `Model`, `CodeIndex`, `ToolProvider` and `Io`.
It has no terminal dependency. `Shared` owns common model/index/memory/leases;
conversations and permissions belong to sessions. The binary owns environment
and CLI parsing. The benchmark crate owns measurement, not workflow decisions.

## Routing and commands

Automatic requests use `choose_flow`, with the closed set `chat`, `review`,
`spike`, `fix`, `implement`, `git`, `service`. One invalid classification can be
repaired. Explicit commands bypass classification. Recent conversation resolves
references; it does not authorize repeating a previous task. Final statuses and
reports from both explicit and automatic runs are retained for follow-up answers.
Automatic chat has no tools. Tool-capable chat remains an internal execution
surface for scoped writing agents and explicit general-purpose use.

The public commands are `/review`, `/spike`, `/fix`, `/implement`, `/git`,
`/service`, with matching headless commands. `kleene mcp` is the separate MCP
server entrypoint. `Session::flows()` lists public workflows; the library also
contains the internal `self-review` stage and accepts project TOML overrides.

## Review

```mermaid
flowchart TD
    Request --> Target{Target}
    Target -->|existing logic| Discover[Find relevant entrypoints and contracts]
    Discover --> Scope[Explicit file scope]
    Target -->|changes| Diff[Local working tree / branch diff]
    Scope --> Context[Source and dependency context]
    Diff --> Context
    Context --> Units[Whole review or per-file agents]
    Units --> Candidates[Private candidates / disproof / missing evidence]
    Candidates --> Validate[Structured report and source citations]
    Validate --> Result[Confirmed findings and explicit limitations]
    Target -->|GitHub PR URL| Remote[MCP: identity, base/head, full diff and pinned source]
    Remote --> Evidence[Plan coverage and observed response citations]
    Evidence --> Result
```

Discovery precedes local diff collection. A request to inspect a described
process cannot be replaced by an unrelated dirty diff, and a clean branch does
not terminate an existing-code review. Only an explicit changes-only scope can
finish with an empty diff. Unresolved or unreadable scoped files stop the run.
Omitted hunks cause splitting; an unfinished child cannot become a clean report.

Discovery is a distinct phase. New file paths measure its progress. Reading
already covered lines at the same source revision does not create progress,
even with different start/end arguments. A stalled discovery is asked to finalize
its scope, then the review phase receives the source. Hashes invalidate line
coverage when the file changes. The model still receives repeated excerpts when
needed; they are explicitly marked as already inspected.

A pull request named by its link is reviewed from its diff (`gh pr diff`) with the instruction files of its
own repository at its base; when the request also asks for it, the validated report is posted as a comment
through the permission gate, and a review that was not posted is not done
([ADR 0008](adr/0008-a-review-posts-its-report-when-asked.md)).

PR review through a connected service uses the common MCP state machine with every model state read-only.
It does not fetch a worktree or assume local source matches the PR.
Evidence quotes refer to actual MCP replies; the model must explain revision,
pagination and logical coverage. These checks establish provenance, not semantic
proof of a finding. Missing required capabilities produce an incomplete result.

## Spike and service operations

```mermaid
flowchart LR
    Plan[Discover tools and record plan] --> Inspect[Observe / invoke a tool]
    Inspect --> Assess[Assess actual evidence]
    Assess -->|next question| Inspect
    Assess -->|spike experiment| Experiment[Private project copy]
    Experiment --> Assess
    Assess -->|all steps supported| Done
    Assess -->|missing data / capability| Blocked[Stuck with reason]
```

`plan_work` records a concrete question and verifiable steps. `assess_result`
references actual call IDs and exact output quotes. Every step needs evidence
before `done`; failures cannot establish completion. `continue` requires a new
observation, and `blocked` can explain missing input without inventing evidence.
Call IDs reused by local providers are normalized before entering conversation.

Spike exposes source readers, read-only MCP tools and an experiment stage.
Experiments use a private `ScratchCopy`, the common process runner and configured
sandbox. Their edits are never merged. An exited assertion failure is evidence;
a timeout or inability to start is incomplete. A source proof can replace an
experiment when appropriate, with its execution limits stated in the report.

Git is an application of `service`, not a second transport. Tools and schemas
come from configured clients. Plans inspect repository/branch/index/diff, execute
only the requested action, and verify its postcondition. A commit does not imply
push. Completion after a mutation requires a successful independent MCP read.
After an ambiguous failure, another mutation is refused until state is reconciled.
Unknown tool effects are treated as potentially mutating.

The stdio client follows `tools/list` cursors, preserves `structuredContent`,
observes cancellation and per-call deadlines, and disconnects after a timeout.
It does not replay requests. Repeated cursors and bounded-frame/catalog violations
are explicit failures. Authentication and service configuration belong to the
configured server; no endpoints or credentials are guessed by the host.

## Fix and implement

```mermaid
flowchart TD
    Intake[Pin required project checks] --> Execute{Task}
    Execute -->|fix| Red[Localize and accept a reproducing failure]
    Red --> Repair[Repair while preserving the accepted check]
    Execute -->|implement| Plan[Acceptance scenarios and dependency-aware units]
    Plan --> Build[Implement and integrate scoped work]
    Repair --> Verify[Run every accumulated check]
    Build --> Verify
    Verify --> Review[Self-review each changed file and its contracts]
    Review -->|bug finding| Reproduce[Reproduce and repair the finding]
    Reproduce --> Verify
    Review -->|no remaining bugs| Accept[Accept the same verified and reviewed snapshot]
```

The typed coordinator uses five subprocess contracts: `intake`, `implement`,
`verify`, `self-review`, `repair-finding`. The implementation subprocess dispatches
the appropriate model FSM. Child completion does not complete the parent.
The original requirement, checks, findings and snapshots cross explicit artifact
ports. Reproduction checks accumulate and cannot be replaced by a later repair.

`current.task` and `current.receipt` bind the outputs of the most recently
executed subprocess. The compiler checks their availability on every incoming
edge, including loops and failure edges. Runtime validation checks artifact type,
trust and snapshot. A template cannot omit mandatory stages and still be accepted.
Task artifacts are journaled under `.kleene/tasks/`.

Self-review visits every task file; code citations are checked against the current
snapshot. Each edit invalidates previous verification/review. Final acceptance
checks snapshot identity, required stages, the patch and unresolved findings.
It does not rerun an unchanged passing verification solely because a read-only
review finished. No commit or push occurs as an implementation side effect.

## Agents

The existing supervisor executes accepted units through the same engine. Read
units inspect their assigned scope. Write units use private source copies,
baseline identities, file scopes and write leases; the parent validates patches,
resolves conflicts and verifies the combined tree. Overlapping writers are merged
into one unit by the dependency planner. A failed child prevents successful sibling
patches from being presented as completed task work.

## Limits and quality

- No aggregate token-spending ceiling and no whole-task/agent wall-clock deadline.
- Context and individual response caps are still required by model capacity.
- A configurable model-call limit prevents runaway work; typed development stages
  share a parent call budget. Delegated agents also have per-run limits.
- Individual shell/MCP calls and checks have configurable timeouts. Interrupts
  propagate into subprocesses and experiments.
- Repeated calls, overlapping source reads, stalled discovery, invalid schema
  retries and repair without progress have distinct stopping/transition rules.
- There is no silent twelve-file review cutoff or forced four-call self-review.

CLI controls are `--max-model-calls`, `--tool-timeout` and `--check-timeout`.
Their defaults are 128 calls, 120 seconds per tool, and 900 seconds per check.
The host retains a transition guard; it is not evidence of successful completion.

Scripted tests check contracts and adversarial transitions. They do not prove
model reasoning quality. Real-model evaluation belongs on isolated inputs with
known outcomes, as specified in [ADR 0006](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0006-quality-is-measured-on-isolated-inputs.md).
