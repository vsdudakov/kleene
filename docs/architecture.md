# Architecture and workflows

Kleene separates **deciding what to do** from **running and checking it**. A model
can suggest a tool call, a plan, or a finding. The engine decides whether the
proposal is allowed, executes tools, records evidence, and chooses the next state.

This guide describes the current implementation. The
[implementation reference](../ARCHITECTURE.md) covers lower-level details and the
[roadmap](../TASKS.md) records experimental acceptance gates.
The [ADRs](adr/README.md) record decisions and their consequences; proposals are
marked separately from the current implementation.

## Components

```mermaid
flowchart TB
    UI[CLI, terminal, or embedding host] <-->|Commands and events| Session[Session]
    Session --> Router[Automatic classifier]
    Session --> Engine[Flow engine]
    Library[TOML states and ordered rules] --> Engine
    Engine <--> Model[Model client]
    Model <--> Endpoint[Configured model server]
    Engine --> Gate[Tool whitelist and permissions]
    Gate --> Registry[Tool registry: built-ins and MCP]
    Registry --> Project[Files, processes, code index]
    Engine --> Checks[Checks, snapshots, report validation]
    Checks --> Project
    Shared[Shared index, memory, model and leases] --> Session
    Session --> State[Conversation, sessions and run logs]
```

| Layer | Owns | Does not decide |
| --- | --- | --- |
| `crates/kleene` | Environment/config loading, input, rendering, JSON output | Whether a model's claim completes a task |
| `Session` | Project, conversation, permissions, routing, persistence | Terminal layout |
| `Engine` | State transitions, budgets, cancellation, execution and completion | Semantic code proposals |
| `Model` | Classification, plans, edits, review candidates | Permission to execute arbitrary operations |
| Tool registry | Offered tools, permission gate, provider dispatch | Which workflow should run |
| Harness steps | Diff/context collection, checks, rollback, report validation | Unrestricted agent instructions |

`kleene-core` takes an explicit `Config` and `Io`; it does not read environment
variables or depend on a terminal. `Shared` lets sessions reuse the model, index,
memory, and write leases. Each session keeps its own conversation and permissions.

## Request routing

```mermaid
flowchart TD
    Request[Latest request] --> Explicit{Explicit flow?}
    Explicit -->|yes| Run[Execute selected flow]
    Explicit -->|no| Classify[Classifier: effort none]
    History[Recent conversation and known projects] --> Classify
    Classify --> Valid{Valid closed-schema selection?}
    Valid -->|invalid, one repair| Classify
    Valid -->|invalid again| Error[Visible routing error]
    Valid -->|valid| Project{Current project?}
    Project -->|no| Select[Report required project root]
    Project -->|yes| Chat{Chat choice?}
    Chat -->|yes| Reply[Answer from conversation without tools]
    Chat -->|no| Run
    Run --> Keep[Store final result for follow-up questions]
    Reply --> Keep
```

The classifier receives the request in its original language. Its only tool is
`choose_flow`, with enums for the six automatic workflows and known projects.
It cannot execute repository tools. Validation permits one format repair.
It classifies the latest message; a request to show a previous review result is
not authorization to rerun that review.

Explicit `chat` retains its general coding tools. The automatic `chat` choice
instead runs a message-and-reply flow with no tools and `none` effort. This
distinction prevents a conversational follow-up from continuing repository work.

## What a flow is

A flow is a directed state machine. Each state runs one step: a model call, a
harness operation, a question to the user, or a handoff. Ordered transition rules
read facts such as `edit.applied`, `check.passes`, `tool.failed`, and counters such
as `turns` and `tries`. The first matching rule selects the next state.

The terminal states are `done` and `stuck`. Execution errors and cancellation
also produce `failed` and `cancelled` results. The UI does not infer success from
the existence of output. Each workflow defines what is sufficient for `done`.

Built-ins live in [`crates/kleene-core/flows`](../crates/kleene-core/flows).
Project and user flow directories can override them. Schemas and references are
checked when a flow is loaded, before it executes.

## Development: plan, execute, verify

```mermaid
flowchart TD
    Context[Attach task context] --> Plan[Plan: medium]
    Plan --> Split{Independent units worth splitting?}
    Split -->|yes| Units[Execute units and collect results]
    Units --> Merge[Merge and verify combined changes]
    Split -->|no| Work[Execute plan: none]
    Work --> Tool{Tool result}
    Tool -->|progress| Work
    Tool -->|failure or repeated call| Diagnose[Next model call: high]
    Diagnose --> Work
    Work --> Verify[Run configured check after edits]
    Verify -->|passes| Done[Done]
    Verify -->|fails, budget remains| Diagnose
    Merge -->|checks pass| Done
    Merge -->|failure| Stop[Incomplete]
    Work -->|budget or loop limit| Stop
```

`work` starts with a `medium` planning call. Ordinary execution and forced edit
steps use `none`. A failed tool, repeated call, or failed verification raises the
next diagnostic call to `high`; ordinary subsequent execution returns to `none`.
Existing progress limits stop runs that keep reading without making the requested
change. When a check is configured, edited code cannot finish without it passing.

Independent units may be delegated. Changing units use isolated workspaces and
patch validation; the combined result must pass the parent check. Small or
dependent tasks stay sequential. See the implementation reference for leases,
permissions, isolation, and merge conditions.

## Shared decomposition and execution

```mermaid
flowchart TD
    Input[Task, original diff, relevant source] --> Graph[Bounded symbols and dependency graph]
    Graph --> Proposal[Model proposes semantic goals and file scopes]
    Proposal --> Validate[Engine checks coverage, scopes and dependencies]
    Validate -->|overlap, cycle or uncertain writers| Combine[Combine into one unit]
    Validate -->|independent units| Agents[Background agents on isolated snapshots]
    Combine --> Agents
    Agents --> Results[All results and usage collected]
    Agents -. while running .-> Parent[Parent gathers boundary context]
    Results --> Complete{Every branch completed?}
    Complete -->|no| Incomplete[Incomplete with branch reasons]
    Complete -->|yes, review| Review[Parent challenges candidates against source]
    Complete -->|yes, changes| Check[Validate patches and run combined checks]
    Complete -->|yes, investigation| Reconcile[Parent verifies and reconciles reports]
    Parent --> Review
```

The shared graph and scope validator serve `review`, `work`, `fix`, and `explore`.
Read-only branches may share context. Dependent writers are combined, so no writer
consumes a stale sibling snapshot. The symbol graph is bounded and approximate:
unresolved calls conservatively prevent parallel writers. Semantic goals still
come from the model; directory layout alone does not determine the split.

Review estimates the relevant context as well as diff size. Branches retain the
original changed hunks and share the analysis allowance rather than each taking
a full-task allowance. The parent gathers cross-file evidence while workers run
and checks their candidates before publishing. JSON, terminal and benchmarks all
use the agents supervisor; nested JSON events carry the child ID and cannot be
mistaken for the root result. See [ADR 0005](adr/0005-workflows-share-dependency-planning.md)
for acceptance gates and limitations.

## Review: analysis is not the published report

```mermaid
flowchart TD
    Diff[Collect diff and relevant context] --> Empty{Any changes?}
    Empty -->|no| NoChanges[Report no changes]
    Empty -->|yes| Analyze[Private analysis: max]
    Analyze --> Need{Missing evidence?}
    Need -->|yes, within limit| Fetch[Fetch exact symbol or source range]
    Fetch --> Analyze
    Need -->|no| Report[Verify findings and structure report: high]
    Report --> Challenge[Discard retracted and unsupported candidates]
    Challenge --> More{Specific evidence still needed?}
    More -->|yes, within limit| Fetch
    More -->|no| Validate[Validate fields, source lines and visibility]
    Validate -->|invalid, one repair| Report
    Validate -->|accepted| Publish[Render and publish final report]
    Validate -->|invalid again| Stop[Incomplete, no draft published]
    More -->|budget exhausted| Stop
```

The analysis call sees the diff, changed definitions, callers, and selected
related code. It uses `max`, a 65,536-token total context allowance and up to 32,768 output tokens. If its response is
empty or truncated, one bounded recovery call can request a concise draft with
`none` with up to 8,192 output tokens; that draft is still private. Parallel
review branches inherit the same 32,768-token analysis limit, rather than dividing
one answer allowance among all workers. An isolated review has up to 60 minutes
for its whole run, subject to earlier parent cancellation or deadlines. The recovery request carries bounded,
untrusted notes from the interrupted analysis, bounded by the remaining context
allowance, so it can finish the same review instead of starting over.

The report stage receives source evidence and the draft in a separate envelope.
Its instruction is to challenge candidates, discard self-refuted claims, and
request concrete missing evidence instead of guessing helper behavior. It must
return `review_report` with structured findings or evidence requests. Verification
uses `high` effort; one schema-repair attempt uses `none` and preserves bounded
notes if the verifier exhausted its answer allowance.

Each retained finding needs a path, line, problem, failure scenario, fix, and a
verbatim excerpt of one to five source lines. The harness checks that the path is contained, the line
exists, the evidence matches, and the line appeared in the supplied diff or
context. It renders the accepted data itself. Raw drafts and rejected proposals
do not become `Answer`, `RunResult.answer`, or a follow-up result.

An empty accepted report says **No confirmed findings**. Citation and structure
checks are deterministic; the judgment that a defect exists still comes from the
model. They do not prove correctness or guarantee that every defect was found.

## Repair: fix and check

```mermaid
flowchart TD
    Check[Run project check] --> Passed{Passes?}
    Passed -->|yes, no additional task| Done[Done]
    Passed -->|yes, requested bug not reproduced| Repro[Propose reproduction]
    Passed -->|no| Gather[Gather failure context]
    Repro --> Gather
    Gather --> Edit[Initial fix: low]
    Edit --> Recheck[Run check after edit]
    Recheck -->|passes| Summary[Summarize changes]
    Summary --> Done
    Recheck -->|worse| Rollback[Rollback last edit]
    Rollback --> Diagnose[Diagnose and repair: high]
    Recheck -->|fails, budget remains| Diagnose
    Diagnose --> Recheck
    Recheck -->|budget exhausted| Stop[Incomplete]
```

The legacy `fix` loop and experimental `fix-pipeline` are distinct.
`fix-pipeline` requires accepted reproduction/verification evidence and tracks
snapshots and typed artifacts. Passing an unrelated command or weakening a test
does not satisfy its repair condition.

## Typed tasks and recoverable commits

```mermaid
flowchart LR
    Request[Task specification] --> Plan[Choose fixed task template]
    Plan --> Preview{Plan only?}
    Preview -->|yes| Show[Show template]
    Preview -->|no| Execute[Execute typed subprocesses]
    Execute --> Verify[Check evidence and snapshot contracts]
    Verify --> Commit{Commit requested?}
    Commit -->|no| Result[Task result]
    Commit -->|yes| Record[Record commit intent]
    Record --> Publish[Publish task-owned commit]
    Publish --> Result
    Record --> Recover[Recover interrupted commit by task ID]
```

Typed subprocesses exchange artifacts through named ports, tied to repository
snapshots. The runtime checks contracts and remaining budgets. `task-commit`
uses commit intent records and preserves unrelated index/worktree changes;
`recover-commit` reconciles an interrupted task-owned publication. These flows
are explicit and are not automatic classifier choices.

## Flow catalog

| Flow | Entry and completion boundary |
| --- | --- |
| `auto` | Classifies and dispatches; records the selected result |
| `chat` | Conversation with tools when explicitly selected; tool-free reply under auto |
| `work` | Plan, execute, check edited work, optionally split and merge |
| `explore` | Read-only code investigation |
| `review` | Private analysis, bounded evidence fetch, checked final report |
| `audit` | Candidate enumeration and chunk judgments; incomplete coverage stays incomplete |
| `fix` | Check-driven edit loop with rollback and stopping limits |
| `fix-pipeline` | Repair with typed reproduction and verification evidence |
| `review-findings` | Read-only review producing typed `report_findings` artifacts |
| `review-fix` | Parent orchestrates review, repairs, and re-review |
| `fix-finding` | Internal repair of a cited finding; parent must re-review |
| `test-write` | Tests must pass the original and detect a mutation |
| `refactor` | Change structure while preserving the check |
| `docs` | Documentation edits under a file policy |
| `task` | Run a typed task template |
| `task-plan` | Preview the chosen template |
| `task-commit` | Execute, verify, and publish a task-owned commit |
| `recover-commit` | Recover a recorded interrupted commit |

## Local index and command changes

The default AST index cache lives in `.kleene/index-cache` inside the project.
Isolated branches always use their own cache, including when the parent has a
custom database path. This keeps unrelated temporary projects from contending
for the shared cache-layout lock. Explicit cache settings remain available for
the primary project.

A command that can write source is observed before and after execution. Actual
source changes count as editing progress and invalidate the previous check,
including partial changes left by a failed command. Commands that only print
scratch results do not reset the progress limit. A shell command's claim that
tests passed does not replace the configured verification step.

## Reasoning, budgets, and UI

Kleene sends the named levels `none`, `minimal`, `low`, `medium`, `high`, `xhigh`,
and `max` directly to the configured server. Server/model support must be checked
independently; an OpenAI-compatible protocol does not imply identical capabilities.

The precedence is a transition's effort override, then the state's effort, then
the configured default. Output limits are separate. A larger context window does
not itself grant more reasoning tokens or permit more workflow calls.

`ModelStarted { effort }` drives the footer's value for each agent. Switching the
view shows that agent's value; background activity does not overwrite it. On
`RunFinished`, the footer returns to the configured default. The same events feed
the spinner, usage statistics, JSON output, and run logs.

## Source map

| Area | Source |
| --- | --- |
| Routing and conversation | [`session/`](../crates/kleene-core/src/session) |
| Flow compiler and facts | [`flow/`](../crates/kleene-core/src/flow) |
| Engine and model calls | [`engine/`](../crates/kleene-core/src/engine) |
| Review report validation | [`review_report.rs`](../crates/kleene-core/src/engine/harness/review_report.rs) |
| Tools and permissions | [`tools/`](../crates/kleene-core/src/tools) |
| Typed contracts | [`subprocess/`](../crates/kleene-core/src/subprocess), [`artifacts/`](../crates/kleene-core/src/artifacts) |
| Isolation and commits | [`workspace/`](../crates/kleene-core/src/workspace), [`commit/`](../crates/kleene-core/src/commit) |
| Terminal | [`ui/`](../crates/kleene/src/ui) |
