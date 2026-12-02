# 0002: The model selects the workflow

Status: accepted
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

Implementation: [routing](../../crates/kleene-core/src/session/routing.rs),
[routing tests](../../crates/kleene-core/src/session/routing_tests.rs),
[typed planner](../../crates/kleene-core/src/planning.rs).

## Consequences

Routing costs a model call but does not need a separate keyword list per language.
A valid enum value can still be the wrong choice; end-to-end tasks must exercise
`auto`, not only explicit flows. Unclear requests can ask for clarification
without granting tools to the conversational response.
