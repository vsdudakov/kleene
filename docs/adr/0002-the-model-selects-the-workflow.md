# 0002: The model selects the workflow

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-02

## Context

Requests arrive in different languages and often refer to a previous result.
Routing by words such as "review" cannot reliably distinguish a new review from
"where is the review?". This record documents the implemented automatic router.

## Decision

Ordinary messages use a model classifier with a closed `choose_flow` schema:
`chat`, `work`, `explore`, `review`, `audit`, or `fix`, plus an allowed project
and a semantic intent (`change`, `operation`, or `read`).
It receives the original request and recent conversation. The engine validates
the selection and permits one bounded repair of an invalid response.

Only the current project and neighboring projects literally named in the request
are eligible. This limits scope; workflow meaning still comes from the model.
The intent controls progress requirements, so text explaining how to run tests
cannot turn a code change into an operation that needs no edit. Incompatible
flow/intent pairs are rejected.

The classifier has no execution tools and uses `none` effort. Explicit commands
and `--flow` bypass it. Automatic `chat` answers from conversation without tools;
an investigation belongs to `explore`. A follow-up about a failed result does
not itself authorize repeating the task. New features and refactoring belong
to `work`; a supplied check command alone is not a reason to choose `fix`.

This decision governs automatic flow selection. The explicit typed `task` entry
points have their own planner contract, including a rules planner; legacy
in-flow progress hints also still use text heuristics. They must not be described
as model-based classification.

Implementation: [routing](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/session/routing.rs),
[routing tests](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/session/routing_tests.rs),
[typed planner](https://github.com/vsdudakov/kleene/blob/e0d997f394c1647cc4d063cce3ca9089ac319ec8/crates/kleene-core/src/planning.rs).

## Consequences

Routing costs a model call but does not need a separate keyword list per language.
A valid enum value can still be the wrong choice; end-to-end tasks must exercise
`auto`, not only explicit flows. Unclear requests can ask for clarification
without granting tools to the conversational response.

## Addendum: 2026-12-03 — preserve references across routed workflows

The classifier and an automatically selected non-chat workflow receive the same
bounded recent conversation (up to eight text messages, 1,500 characters each).
The workflow receives it as reference context before the unchanged current
request. Tool calls, tool results, private review drafts and file visibility are
not transferred. Child units keep their explicitly assigned scope.

Routed results retain engine-owned flow, terminal status, report presence and
stop reason alongside the report. A completed empty review is distinguished
from an absent report; the reply prompt must not reinterpret zero confirmed
findings as an interrupted run or as proof that the code has no defects.

## 2026-12-03: canonical development commands

[ADR 0007](0007-development-workflows-and-mcp-operations.md) replaces the workflow enum with chat, review, spike, fix, implement, git and service. Explicit commands use the same execution paths and record final results for follow-up conversation. The separate keyword-based task planner is removed.
