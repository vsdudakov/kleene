# 0006: Quality is measured on isolated inputs

Status: accepted
Date: 2026-12-02

## Context

Scripted tests can prove that a state transition or permission gate works while
a real model still misses a defect. Testing repeatedly in a person's working
repository changes the input and exposes their work to experimental behavior.

## Decision

Keep deterministic execution tests and model-backed quality measurements separate.
Run model tasks in fresh independent project copies. Preserve task inputs,
acceptance checks, protected files, output, and failure reasons. The process
benchmark passes protection scopes to the actual CLI, not only its final grader.

Freeze a real tracked diff as a base archive, exact binary patch, source commit,
and checksums. Each replay reconstructs and verifies that same diff in a temporary
checkout. Expectations and executable reproductions stay outside the code shown
to the model. Private source, fixtures, and reports stay outside version control.

Record the client commit and binary hash, model, effort policy, budgets, task
order, repetitions, concurrency, calls, tokens, and timing. Keep failed runs.
Location grading is useful for regression checks but does not prove that the
finding's explanation is correct; inspect real-case reports against reproductions.

Implementation: [benchmark runner](../../crates/kleene-bench/src/main.rs),
[process adapter](../../crates/kleene-bench/src/runners/kleene.rs),
[review replay](https://github.com/vsdudakov/kleene/blob/70d87bcd31beb058b42ec67d61f66867131a121c/bench/harness/review/replay.py),
[benchmark instructions](../../bench/README.md).

## Consequences

A new client can be tested without using the person's active checkout as a
trial. Quality failures, infrastructure failures, and rejected reports remain
distinct evidence. One successful run is not a stability estimate. Sequential
latency and latency under concurrent load are different measurements; report
them separately and never claim a speedup from incomparable conditions.

## Fixture correction, 2026-12-02

The synthetic discount example described the final price as rounded down, while
its unchanged implementation and hidden assertions round the discount amount
before subtracting it. Clarify that public contract in the generated source for
all three languages. Preserve the hidden inputs, assertions, and earlier failed
runs. Runs using the clarified fixture must be identified separately; they are
not directly comparable to runs with the ambiguous comment.
