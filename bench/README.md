# Benchmarks

`slm-bench` measures coding agents — slm and others — on suites of tasks, for
quality and for speed. Every number it reports comes with its conditions and
its noise.

```sh
cargo build --release
./target/release/slm-bench validate synthetic-test          # every task fails as given and passes with its reference
./target/release/slm-bench run synthetic-test --agent slm --runs 3 --seed 42 --label shipped
./target/release/slm-bench run synthetic-test --agent slm:samples=1 --runs 3 --seed 42 --label samples1
./target/release/slm-bench run synthetic-test --agent opencode:lean --runs 3 --seed 42 --label lean
./target/release/slm-bench compare bench/results/A.jsonl bench/results/B.jsonl
./target/release/slm-bench report bench/results/*.jsonl --out bench/REPORT.md
./target/release/slm-bench report bench/results/*.jsonl --out bench/report.html --html
./target/release/slm-bench gate --baseline bench/results/A.jsonl bench/results/B.jsonl --max-drop 5 --max-slowdown 20
```

## Agents

| agent | what runs |
|---|---|
| `slm[:samples=N,effort=E,context=T,flow=F]` | slm in process, with a clean configuration (no user memory, rules, hooks or sessions), auto mode |
| `slm-process[:…]` | the release binary: `slm run --flow … --json --auto` |
| `opencode:<agent>` | `opencode run --agent <agent> --auto --format json` (e.g. `lean`, `build`) |
| `claude`, `codex` | `claude -p`, `codex exec --full-auto`; only with `SLM_BENCH_EXTERNAL=1`, as they use your own account |

Every agent gets the same words: the task, and for a fix the check to make
pass. Same time limit, same model endpoint (`SLM_BASE_URL`, `SLM_MODEL`), a
fresh copy per run.

## Suites

### `synthetic-dev`, `synthetic-test` (45 tasks)

Synthetic code written for this bench (`bench/gen/libs.py`): the same small
shop library — money, tax, cart, stock, durations, text, statistics,
key=value parsing, invoices built from them, and a tiny JSX component — in
Rust (std only), Python (stdlib, `unittest`) and TypeScript (`tsc` and
`node --test`, no runtime dependency). Nothing is copied from public code, so
no model has seen the tasks.

Each task (`bench/gen/tasks.py`) is the correct library changed: a planted bug,
a function replaced by a stub, a broken call or import, duplicated code, or a
missing test file. Per language:

| category | tasks | graded by |
|---|---|---|
| bug (easy, one file) | 2 | hidden tests: fail-to-pass for the behaviour, pass-to-pass for the rest |
| multi-file bug (medium) | 2 | the same; the failure shows in one module, the cause is in another |
| feature from a spec (medium) | 2 | hidden tests of the spec |
| refactor preserving behaviour (medium) | 1 | hidden tests of the behaviour and of the new structure |
| build or type error (easy) | 2 | hidden tests once it builds |
| test writing (medium) | 2 | mutation: the written tests pass on the code and fail on a planted mutant |
| review, planted bug | 2 | the answer names the file and line (±2) |
| review, clean change | 1 | the answer reports no finding (measures false positives) |
| large-repository bug (hard) | 1 | hidden tests, in a ~400-file repository |

Sizes: tiny (the library, ~15 files), medium (+40 distractor modules), large
(+400 modules in 10 folders that call each other and the library, never the
target code). `bench/gen/make.py` generates every task deterministically at
run time; nothing generated is committed.

**Hidden grading.** The agent's copy holds the code and its visible tests. The
grading files — hidden tests, `grade.sh`, the mutant, the reference solution —
are written beside it (`<copy>.hidden`) and used only after the agent
finishes. A run fails if it changed a protected file (the visible tests, or
the code in a test-writing task), checked by fingerprint.

**Validated.** `slm-bench validate <suite>` builds every task, checks that its
grading fails as given and passes with the reference solution (and that the
reference touches no protected file), and that every review has a change to
review. Run it whenever the generator changes.

**Splits.** `dev` (22 tasks) is for tuning slm; `test` (23 tasks) is held out:
headline numbers come from `test`.

**Offline and deterministic.** Rust uses only std, Python only the standard
library, TypeScript the `tsc` and `@types/node` in a local cache
(`~/.cache/slm-bench/node_modules`, `SLM_BENCH_NODE_MODULES`). No check reads
the time, the network or random numbers.

### `toy`, `review-seeded` (3 tasks each)

The first three projects (rust, py, ts) of `${TMPDIR}bench-base.tgz` with a
failing check each, and the same projects with a planted bug to review. Kept
for continuity with earlier numbers; their checks are visible (no hidden
grading).

## Method

- A fresh copy per run, committed at its start so the run's changes are
  exactly `git status`; a shared `CARGO_TARGET_DIR` per suite; the check runs
  once before the clock starts, so a warm build cache favours no run.
- Tasks run in a shuffled order from a recorded seed; one at a time by default
  (`--parallel N` for throughput, recorded as such).
- Per run: pass or the failure (no edit, tampered, check or grading fails,
  review missed, false positive, timeout, crash, gave up), wall time, model time
  and the rest, model calls, prompt, completion and cached tokens, mean time to
  first token, tool calls by name, files changed, diff size.
- Per task and suite: pass rate with a Wilson 95 % interval, pass@k (unbiased,
  k = runs per task), mean, median and p90 time, tokens per pass, the share of
  prompt tokens served from the cache.
- Comparisons only between results of the same suite; a difference is flagged
  (⚑) only beyond the noise: non-overlapping Wilson intervals for pass rates, a
  bootstrap interval of the time difference that excludes zero.
- Results: `bench/results/<time>-<suite>-<label>.jsonl` (the conditions, then one
  line per run) and `.summary.json`. Conditions: slm commit and whether the
  tree was dirty, model, endpoint, what the engine serves, machine, runs,
  concurrency, seed, overrides.
