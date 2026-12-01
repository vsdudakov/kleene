# Benchmark report

Synthetic suites (`bench/README.md`): 45 tasks in Rust, Python and
TypeScript/React with hidden grading, a dev split (22 tasks) for tuning and a
held-out test split (23 tasks) touched once per configuration. Every task runs
3 times; rates carry 95% Wilson intervals. Model: inkling-2-mini on gr8 (the
same endpoint for every agent). The generated tables are in
`bench/report.html`.

## Headline (synthetic-test, before tuning)

| agent | passed | fix | chat | review | median s |
|---|---|---|---|---|---|
| slm, shipped (samples 3) | **56/69 = 81%** (70–89%) | 36/42 | 5/12 | **15/15** | **9.2** |
| slm, samples 1 | 55/69 = 80% (69–88%) | 36/42 | 4/12 | 15/15 | 6.0 |
| OpenCode lean | **62/69 = 90%** (81–95%) | **42/42** | **12/12** | 8/15 | 14.1 |
| OpenCode build | **64/69 = 93%** (84–97%) | 42/42 | 12/12 | 10/15 | 13.1 |

- OpenCode passes more tasks: every fix and every chat task (writing tests,
  refactors), where slm passed 36/42 and 5/12. The intervals overlap
  (70–89% against 81–95%), but the per-kind gap on chat tasks is not noise.
- slm is faster (median 9.2 s against 14.1 s) and the better reviewer: it
  found every planted bug and raised nothing on clean changes (15/15);
  OpenCode missed or over-reported 5–7 of 15.
- Three answers at once from the second call on (`samples = 3`, the shipped
  default) made no difference to quality (81% against 80% on test, 67%
  against 73% on dev) and cost time (median 9.2 s against 6.0 s).
- slm's failures were almost all `no_edit` (the run ended with no file
  changed).

The slm runs above recorded 0 for tokens and model time: the engine wrote its
usage only to the run log, never as an event, and the copies with the logs
were removed after each run, so those columns cannot be re-derived. Fixed
(`8175b22`); the runs from here on carry tokens, and the bench keeps each
run's log and trajectory in `bench/results/logs/` (not committed). OpenCode's
cached tokens were not counted in its prompt; fixed and its two results
re-derived (`83d5f29`).

## Why slm failed: the no_edit runs, classified (dev, round 0)

The shipped configuration again on dev with every log kept (46/66 = 70%).
Of its 20 failures, from the logs (`reply` records: how each reply ended,
its words and its calls):

| cause | runs | what happened |
|---|---|---|
| the fix ended before the model was asked | 9 | the visible check already passed (a bug no visible test catches, a feature, an import only the hidden tests use), and the fix flow's first rule was "check passes → done" |
| the requested test file was refused | 7 | test files were protected for every change, so writing `tests/new_test.py` was refused and the model, correctly, would not go around it |
| the edit was wrong | 2 | edited, visible check passed, hidden tests failed |
| read loop | 1 | twelve `shell` reads, "Now I'll make the change.", never did |
| review missed | 1 | |
| truncated reply / malformed or plain-text call | 0 | no reply ended at its token limit; every call parsed |

So 16 of 20 failures were the harness refusing or skipping the work, not the
model failing to act.

## Tuning rounds (dev only)

Each round is one change on top of the one before, measured on dev (22
tasks × 3). Test was not looked at during tuning.

| round | change | dev passed | fix | chat | review | median s |
|---|---|---|---|---|---|---|
| r0 | shipped (logged) | 46/66 = 70% | 28/39 | 7/15 | 11/12 | 12.3 |

## Adding tests to existing test files (synthetic-test, after both reviews)

Before, kleene refused every edit of an existing test file, so a model that
put new tests next to the old ones was refused. Now an edit that keeps every
line of the file (unchanged, in order) is applied; changing, moving or
deleting a line is still refused, `--protect` globs stay whole, and the
bench's tamper check still catches a changed protected test.

| run | passed | fix | chat | of which write tests | review | median s |
|---|---|---|---|---|---|---|
| kleene `0feeaaf` (before) | 66/69 = 96% | 42/42 | 9/12 | 6/9 (3 × refused) | 15/15 | 6.0 |
| kleene `9a3c126` (after) | **68/69 = 99%** (92–100%) | 42/42 | 11/12 | **9/9** | 15/15 | 7.3 |
| OpenCode build | 64/69 = 93% | 42/42 | 12/12 | 9/9 | 10/15 | 13.1 |
| OpenCode lean | 62/69 = 90% | 42/42 | 12/12 | 9/9 | 8/15 | 14.1 |

The one failure left is a refactor (`py-refactor-format`, no edit, 1 of 3).

Only the test-writing tasks, 3 runs each:

| build | synthetic-test | synthetic-dev |
|---|---|---|
| `0feeaaf` (before) | 6/9 (3 × refused) | 6/9 (3 × refused) |
| `3b8b2b9` (tests may grow) | 8/9 (1 × stuck: the model checked its finished tests with shell commands and the ladder pushed it into edits it did not need) | — |
| `9a3c126` (after a change, a long streak runs the check) | **9/9** | 8/9 (1 × tampered: the model's own `perl -pi` mutation testing left `src/` changed) |
| `17e6031` (a shell command cannot change a `--protect` file) | — | 8/9 (1 × grade fails: its tests missed a hidden mutant; no tampering) |


## P1 test-writing development probe (2026-12-01)

One independently graded Python boundary task, three paired runs per configuration,
seed 101, inkling-2-mini. Both the existing chat flow and `test-write` passed 3/3.
Median latency was 24.1 s versus 13.8 s; tokens per success 20.9K versus 3.5K.
The new flow used two model calls per run. The grader checks unchanged implementation
bytes, a passing original, and an assertion failure on a boundary mutant.

This is a development probe on **one task**, not evidence of general improvement.
A bootstrap interval over one task is degenerate and is not used for acceptance.
It does not replace the failed/incomplete P0 gates or the P5 held-out evaluation.
Local records: `bench/results/20261201-1348-test-write-dev-p1-tests-{a,b}.jsonl`.


## P2 isolated-writer development probe (2026-12-01)

The first paired probe failed 0/3 on each side: Python diagnostics created
`.ruff_cache`, which was incorrectly treated as an out-of-scope source edit.
The parent correctly refused publication. A regression test now covers Python
unit edits, and this generated cache is excluded from input snapshots.

The same task, seed 102 and three runs were repeated after the fix. One writer and
two writers both passed 3/3. Median latency was 28.8 s vs 19.9 s; p95 29.1 s vs
25.0 s; tokens/success 43.7K vs 44.6K. The in-process runner now includes child
usage; all six records were checked against parent and child usage logs. The first
probe's token accounting was incomplete and must not be compared as task cost.

This is one independent-pair development task, not broad quality or throughput
acceptance. One changing branch remains the default. Records:
`bench/results/20261201-1412-parallel-dev-p2-writers-r2-{a,b}.jsonl`.


## P3 task-catalog development probe (2026-12-01)

Four existing Python tasks from `pipeline-dev` (build/import, new function,
local bug, multi-file bug), three paired runs each, seed 103, inkling-2-mini.
The same compiled implementation runs `fix-pipeline` and the new `task` router;
this isolates the task composition choice, not all changes since the original
Kleene baseline. No tasks, grading or protections were changed for this probe.

| agent | passed | p50 s | p95 s | tokens/success, including failures |
|---|---|---|---|---|
| `fix-pipeline` | 10/12 | 6.7 | 27.8 | 8.3K |
| `task` | 11/12 | 15.7 | 39.5 | 24.7K |

The task-averaged difference is +8.3 percentage points, with a 95% task-bootstrap
interval of +0.0 to +25.0 pp. Four task clusters are too few for a broad quality
claim. Both variants failed on the import task: the baseline twice, candidate
once. Logs show ineffective reproduction/repair attempts reaching their budgets;
these are recorded failures, not successful task completion.

The new catalog is about 2.3 times slower at the median and costs about 3 times
as many tokens per success on this sample. Features add review and verification
stages, and model trajectories differ between repeated runs; the aggregate
measurement does not identify each mechanism's causal cost. This is **not a
performance acceptance pass** and does not supersede the failed P0 gates.

Records: `bench/results/20261201-1501-pipeline-dev-p3-task-r1-{a,b}.jsonl` and
`bench/results/20261201-1501-pipeline-dev-p3-task-r1.paired.md`.
