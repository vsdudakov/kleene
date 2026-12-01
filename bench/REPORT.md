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
