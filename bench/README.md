# Benchmarks

`kleene-bench` measures coding agents — kleene and others — on suites of tasks, for
quality and for speed. Every number it reports comes with its conditions and
its noise.

```sh
cargo build --release
./target/release/kleene-bench validate synthetic-test          # every task fails as given and passes with its reference
./target/release/kleene-bench run synthetic-test --agent kleene --runs 3 --seed 42 --label shipped
./target/release/kleene-bench run synthetic-test --agent kleene:samples=1 --runs 3 --seed 42 --label samples1
./target/release/kleene-bench run synthetic-test --agent opencode:lean --runs 3 --seed 42 --label lean
./target/release/kleene-bench compare bench/results/A.jsonl bench/results/B.jsonl
./target/release/kleene-bench report bench/results/*.jsonl --out bench/REPORT.md
./target/release/kleene-bench report bench/results/*.jsonl --out bench/report.html --html
./target/release/kleene-bench gate --baseline bench/results/A.jsonl bench/results/B.jsonl --max-drop 5 --max-slowdown 20
```

## Agents

| agent | what runs |
|---|---|
| `kleene[:samples=N,effort=E,context=T,flow=F]` | kleene in process, with a clean configuration (no user memory, rules, hooks or sessions), auto mode |
| `kleene-process[:…]` | the release binary: `kleene run --flow … --json --auto` |
| `opencode:<agent>` | `opencode run --agent <agent> --auto --format json` (e.g. `lean`, `build`) |
| `claude`, `codex` | `claude -p`, `codex exec --full-auto`; only with `KLEENE_BENCH_EXTERNAL=1`, as they use your own account |

Every agent gets the same words: the task, and for a fix the check to make
pass. Same time limit, same model endpoint (`KLEENE_BASE_URL`, `KLEENE_MODEL`), a
fresh copy per run.

## Suites

### `synthetic-dev`, `synthetic-test` (48 tasks)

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

Besides these, dev has three tasks from real use: `py-review-i18n` (a
translation table grows and its new keys are used elsewhere; the right review
finds nothing), `py-op-update-main` (a remote one commit ahead; pass: its head
is in the project's history) and `py-op-ignore-discard` (a dirty tree; pass:
`.tool/` ignored and every other change gone). Operation tasks use the suite
fields `dirty = true` (the setup stays uncommitted) and `edits = false` (no
change need be left), and their reference solution is a script of commands
(`solution.sh`).

Sizes: tiny (the library, ~15 files), medium (+40 distractor modules), large
(+400 modules in 10 folders that call each other and the library, never the
target code). `bench/gen/make.py` generates every task deterministically at
run time; nothing generated is committed.

**Hidden grading.** The agent's copy holds the code and its visible tests. The
grading files — hidden tests, `grade.sh`, the mutant, the reference solution —
are written beside it (`<copy>.hidden`) and used only after the agent
finishes. A run fails if it changed a protected file (the visible tests, or
the code in a test-writing task), checked by fingerprint.

**Validated.** `kleene-bench validate <suite>` builds every task, checks that its
grading fails as given and passes with the reference solution (and that the
reference touches no protected file), and that every review has a change to
review. Run it whenever the generator changes.

**Splits.** `dev` (25 tasks) is for tuning kleene; `test` (23 tasks) is held out:
headline numbers come from `test`.

**Offline and deterministic.** Rust uses only std, Python only the standard
library, TypeScript the `tsc` and `@types/node` in a local cache
(`~/.cache/kleene-bench/node_modules`, `KLEENE_BENCH_NODE_MODULES`). No check reads
the time, the network or random numbers.

### `toy`, `review-seeded` (3 tasks each)

The first three projects (rust, py, ts) of `${TMPDIR}bench-base.tgz` with a
failing check each, and the same projects with a planted bug to review. Kept
for continuity with earlier numbers; their checks are visible (no hidden
grading).

### A suite file

A suite is TOML: `name`, `[defaults]` for every task, then `[[tasks]]`.
Each field of a task:

| field | meaning |
|---|---|
| `id`, `kind` (`fix`, `chat`, `review`), `language`, `tags` | what the task is; a `category:` tag groups results |
| `archive` + `folder`, or `repo` + `commit` (+ `clone_from`), or `generate` | where the copy comes from: a folder of a tarball, a commit of a repository, or a command that writes it (`{dir}`, `{hidden}`) |
| `setup` | a command run in the fresh copy before the agent (plants a bug); committed as the start, except for reviews and `dirty = true` tasks, whose setup stays uncommitted |
| `dirty` | the setup's changes stay uncommitted: the agent starts from a dirty tree |
| `text` | what the agent is asked |
| `check` | the project's check, given to the agent |
| `protect` | globs no run may change (checked by fingerprint: `tampered`) |
| `grade` | the hidden grading, run after the agent with the grading folder named for it |
| `pass_check` | the check must pass after the run (default: true for a fix with no `grade`) |
| `files` | only these files may change (`wrong_files` otherwise) |
| `command` | one more command that must succeed after the run |
| `edits` | the run must leave a change (default true; false for work done by commands, such as a merge) |
| `review` | for a review: the `path:line` it must name (±2 lines), or `none` for a change with nothing wrong |
| `timeout` | seconds |

Copies are made fresh for every run: a generated task is written anew, an
archive is copied with `cp -R` and a repository cloned, so every file of a
copy has the time it was made, and the build cache a suite's copies share
never takes a copy's changed file as already built. kleene's own copies (for
sampled answers and mutants) are given fresh times the same way.

## Replaying a real uncommitted review

Use Python 3.12+ to freeze a local repository's tracked changes. The source
repository is read only. Store fixtures privately: they contain its source.

```sh
python3 bench/review_replay.py freeze /path/to/project .kleene/review-fixtures/case-1
python3 bench/review_replay.py run .kleene/review-fixtures/case-1 \
  .kleene/review-results/case-1-run-1 --binary target/release/kleene \
  --request 'Review the changes'
```

The fixture stores the base archive, exact binary diff, commit ID, and SHA-256
checksums. Each run creates a fresh temporary checkout and verifies that the
replayed diff is byte-identical. It keeps JSON events, the final report, usage,
and a result record. A timeout, missing final answer, unfinished run, or changed
source fails the run. Existing fixture and output directories are never replaced.
Only tracked changes relative to HEAD are captured; untracked files are excluded.

To make a repeatable quality check, add `expected.json` beside `manifest.json`:

```json
{
  "required": [
    {"id": "known-regression", "path": "src/example.rs", "line_min": 40, "line_max": 44}
  ],
  "forbidden": [
    {"id": "known-false-positive", "path": "src/other.rs", "line_min": 10, "line_max": 14}
  ]
}
```

Choose expectations from independently inspected code or executable reproductions.
Location checks detect missed findings and known false positives; they do not
prove the correctness of the report's prose. Keep reproductions and review notes
beside the fixture, outside the checkout shown to the model. Do not commit private
fixture archives, patches, or reports to the public repository.

```sh
python3 -m unittest discover -s bench -p test_review_replay.py
```

## Comparing two configurations

`kleene-bench pair <suite> --a <baseline> --b <candidate> --runs 3` runs both
on the same tasks in one session, their runs shuffled together so a busy
endpoint or a slow hour hits both alike, and writes both results and a paired
comparison: success rates task by task with a 95% interval from a bootstrap
over tasks (each task's runs kept together), p50/p95 time, tokens per success
(every model call, sampled answers too) and the failure taxonomy.
`kleene-bench paired <a.jsonl> <b.jsonl>` compares two existing results the
same way. Every run is filed under one of: `harness_error`, `timeout`,
`no_edit`, `invalid_call` (no edit, and tool calls that were refused as
malformed or not offered), `not_localized` (the files the reference changes
never entered the agent's context, from its run log), `wrong_check` (it ended
believing its check, the hidden grading failed), `wrong_edit` (it gave up
after editing), `tampered`, `review_missed`, `false_positive`.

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
  line per run) and `.summary.json`. Conditions: kleene commit and whether the
  tree was dirty, model, endpoint, what the engine serves, machine, runs,
  concurrency, seed, overrides.

## Subprocess pipeline experiment

The original `fix` is retained as the baseline; `fix-pipeline` is the P0 candidate.
The pipeline is opt-in until all gates pass. `pipeline-dev` is the fixed subset of
all 13 `fix` tasks from `synthetic-dev`; it does not include held-out tasks.
`audit-dev` covers small, multi-file and empty enumeration before the comparison.

```
kleene-bench run audit-dev --runs 3 --label a0 --seed 1201
kleene-bench pair pipeline-dev --a kleene:flow=fix --b kleene:flow=fix-pipeline --runs 3 --label p0 --seed 1201
kleene-bench pipeline-gate <p0-a.jsonl> <p0-b.jsonl> --recovery <recovery.json>
```

`pipeline-gate` applies the fixed design thresholds, rejects unmatched/duplicate
runs and missing recovery evidence, and includes failed runs in cost and latency.
A recovery report has `passed: true` and boolean `cases` named `before_publish`,
`after_publish`, `stale_restart`, `cancelled_check`. Produce it only after the
corresponding journal, stale-evidence and cancellation tests pass. It attests to
safe evidence recovery, not automatic resumption of a model conversation or git
operation. Those remain separate acceptance work.

Experimental boundaries: P0 records recoverable input bytes, conventional tests,
configuration and explicitly protected paths; uncommon check helpers require
explicit protection. Environment identity is scoped to a run, so evidence is not
reused across invocations. Symlink inputs fail explicitly. Sampling and changing
child branches are disabled in this first candidate; the shipped baseline keeps
its original policy. This compares the full P0 candidate, not a pure ablation of
artifact storage. No success claim is inferred from schema validity alone.

The first complete paired experiment (`20261201-1047-pipeline-dev-p0-r1`) failed
acceptance: 29/39 baseline vs 25/39 candidate and excessive p95. A follow-up audit of final run statuses finds
five false done on each side; the original taxonomy-based count missed one
baseline case without edits. It remains evidence of a regression, not an accepted milestone. Subsequent
experiments retain the same tasks, hidden grading and protection masks. The next
candidate reproduces via an additional permission-gated command when tests are
protected; it always retains the original check. Source/binary manifests identify
which implementation each experiment actually measured.

False done is now measured from an explicit agent completion status combined
with independent task acceptance, including done-without-edit failures. It is
not inferred from the diagnostic taxonomy. Legacy P0 files recover statuses
from the matching saved `run_finished` events; missing or ambiguous statuses
invalidate that gate. Recovery never rewrites the measurement files. External
runners without an explicit completion signal record an unknown status.

The `p0-r2` follow-up was stopped during a local endpoint outage; its retained logs
are diagnostic evidence only, not a complete paired result. See
`results/p0-r2-status.json`. Re-run the full pair with the frozen next candidate
once the endpoint is healthy; do not splice measurements from different binaries.

## GitHub Actions

**CI** runs `cargo fmt`, `cargo clippy --locked --workspace --all-targets -- -D warnings`,
`cargo test --locked --workspace` (Linux and macOS), actionlint, and fixture
validation for `synthetic-dev` and `audit-dev` on each PR and push to main.
These checks need no model or secrets and do not access the held-out suite.

**Bench** is dispatched from Actions → Bench → Run workflow:

- `validate` (default): validate the selected development suite without a model.
- `run`: measure one Kleene configuration, one task at a time.
- `pair`: compare `kleene:flow=fix` with `kleene:flow=fix-pipeline` on
  `pipeline-dev`, shuffled together. Use at least three repetitions for P0 analysis.

Before model measurements, set Actions variables `KLEENE_BASE_URL` (including `/v1`)
and `KLEENE_MODEL` in the repository or the `bench` environment.
The endpoint must be reachable **from the runner**; the developer's local tunnel
is not available on GitHub-hosted runners. Authentication/access will be connected
when server credentials are provided. Do not embed credentials in URLs: URLs are
recorded in measurement results. The current client expects a locally accessible
or network-protected endpoint without per-request authentication.

The default runner is `ubuntu-24.04`. For a dedicated runner with model access,
set the **repository** variable `BENCH_RUNNER` to a JSON label array, for example
`["self-hosted", "linux", "kleene-bench"]`. Use an isolated disposable runner:
benchmark agents execute code. Model jobs run only from main, in the `bench`
environment; PR checks always use GitHub-hosted runners. PRs do not start model
benchmarks automatically.

The workflow checks model access before building, serializes measurements, and
has a three-hour job timeout. JSONL measurements, summary JSON, Markdown reports
and tool versions are saved as a 30-day artifact and the report appears in the run
summary. Raw agent transcripts and snapshots are not uploaded. A green job means
the measurement completed, **not** that P0 passed; apply `pipeline-gate` with
actual recovery evidence separately. Missing access or result files fails the job.

TypeScript dependencies are pinned in `bench/toolchain/package-lock.json` and
installed outside the checkout. To reproduce dependency setup locally:

```sh
npm ci --prefix bench/toolchain --ignore-scripts --no-audit --no-fund
export KLEENE_BENCH_NODE_MODULES="$PWD/bench/toolchain/node_modules"
cargo run --locked -p kleene-bench -- validate synthetic-dev
```


### Frozen executable comparisons

`kleene-process:binary=/absolute/path/to/kleene,flow=task` selects a retained binary
instead of the current release executable. The result conditions record its
SHA-256 digest. Only the process runner accepts `binary`; normal `kleene` runs
in-process. Use the same runner mode for both sides of a timing comparison.
The process runner uses CLI settings and the hidden grader enforces protected-file
constraints; its configuration is not identical to the isolated in-process runner.

`KLEENE_BENCH_OPENCODE_MODEL=gx10/inkling-2-mini` explicitly pins OpenCode's model
for comparative runs and is recorded in runner overrides. Without this variable,
the installed OpenCode configuration continues to choose its model.

P5 freezes source revision, executable hashes, suite hash, task/run counts, seed,
model and runner conditions before the test-set runs. The existing `synthetic-test`
was used in earlier historical experiments; it is held out from current P1–P5
tuning, not a completely new or never-exposed set. Do not tune the current candidate
on its results. An incomplete run or missing recovery evidence is not acceptance.


### Parallel quality and serial latency

`pair ... --parallel 8` runs shuffled tasks from both configurations concurrently.
Parallel runs require process runners (`kleene-process` or `opencode`); each run
has its own Cargo target directory and one Cargo build job. The same environment
is used for warm-up, agent commands and hidden grading. Conditions record worker
count and build-output policy. Use `--parallel 1` for latency comparisons: wall
time under concurrent model load measures contention, not isolated response time.

Each completed run is flushed and synced into a `.partial` checkpoint. A completed
series also writes the final `.jsonl` and summary. Partial files are diagnostic
progress, not a completed acceptance result; no interrupted runs are silently
spliced into a later series.

P5 grading rejects empty review answers and explicitly unfinished reviews for
all runners. Earlier historical files retain their original grading; they are
not directly interchangeable with P5 results. External runners without an explicit
successful-completion signal retain unknown `reported_done`, rather than claiming
a zero false-done rate.
