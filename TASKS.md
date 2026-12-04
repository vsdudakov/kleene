# Tasks

Updated 2026-12-02. Implementation, regression results, and comparative acceptance
are tracked separately. An unchecked acceptance gate remains open even when its
implementation is in `main`. Historical measurements are in
[bench/REPORT.md](bench/REPORT.md); earlier task lists remain in Git history.

## Current priority: a valid baseline for the current workflows

Added 2026-12-04. The sections below describe `2e772e6` and the removed
`synthetic-test` suite; the development workflows were replaced after it
(`37cda1d`) and have no model-backed measurement yet.

- [x] Runs lost to the endpoint or a suspended computer are started again and
  recorded apart from agent failures; sessions of several messages
  (`kleene run --then`, suite `followup`). See [bench/README.md](bench/README.md).
- [ ] Baseline of `daily` (40 cases) on the committed release binary.
- [ ] The same cases as ordinary messages (`flow=auto`) against one tool loop
  with the whole conversation (`flow=chat`), before changing the default path.

## Earlier priority: reliable review and release validation

Latest installed code: `2e772e6` (built from `main`; installed binary checked
against `target/release/kleene`). Quality takes priority over latency. Keep failed
attempts and measure speed without changing tasks, expected findings, or grading.

- [x] Workspace checks: 369 Rust tests, strict Clippy and formatting. The three
  Python replay tests and the terminal parallel-agent smoke check also passed.
- [x] Automatic workflow selection uses the model's closed schema, not a list of
  language-specific keywords. Explicit flows bypass the classifier.
- [x] Split review by semantic goals and original function/hunk groups; preserve
  every original hunk and share changed helper context across boundaries.
- [x] All 20 parts of the frozen review completed after retrying the two report
  validations rejected for long source ranges. The real parent retained both
  required defects and excluded the known false path-traversal and Git-format
  claims. The frozen source remained unchanged.
- [x] Installed `2e772e6`: all 23 `synthetic-test` tasks passed (three workers;
  mean 30.3 s, median 24.8 s, p90 64.8 s; parent review ran concurrently).
- [ ] Confirm all CI jobs for the current release. At this update, `2e772e6`
  passed Linux tests, lint and fixture validation; its macOS job was queued.
- [ ] Obtain a fresh uninterrupted full CLI review on the latest code. The
  successful resumed review combines 18 completed parts from `0d86608` with two
  revalidated drafts and a new parent report; it is not a fresh end-to-end pass.
- [ ] Measure review latency without a simultaneous benchmark, identify remaining
  slow parts, and verify a speed improvement without losing confirmed findings.
- [ ] Close [ADR 0005](docs/adr/0005-workflows-share-dependency-planning.md) only
  after its remaining model-backed acceptance gates pass. It remains proposed.

### Evidence from the current release work

These are regression results on exposed inputs, not a new held-out comparison.
Private source, fixture archives, and detailed run logs stay under ignored
`.kleene/`; do not publish the frozen repository contents.

| Build / check | Result | Scope and limitation |
| --- | --- | --- |
| `0d86608` CI | All jobs passed | Linux, macOS, format/Clippy, workflow lint, fixture validation |
| `0d86608` installed client | 23/23 synthetic-test tasks passed | Two workers; mean 35.2 s, median 30.1 s, p90 77.1 s; review ran concurrently |
| `0d86608` full frozen review | 18 done, 2 stuck | 480.0 s; both failures were the five-line evidence-range limit; no final report |
| `2e772e6` targeted review recovery | 20 completed parts, parent report passed fixture checks | Reused completed work; two validations rerun, then the parent rerun; no claim of fresh full-run latency |
| `2e772e6` installed client | 23/23 synthetic-test tasks passed | Three workers; mean 30.3 s, median 24.8 s, p90 64.8 s; parent review ran concurrently |
| `2e772e6` local checks | 369 Rust tests passed; Clippy and format passed | Includes accepting a real longer source range while rejecting an oversized range |

Local evidence directories:

- `.kleene/bench-results/new-client-0d86608-final/`
- `.kleene/bench-results/new-client-2e772e6-final/`
- `.kleene/review-results/underdy-0d86608-full/` (failed attempt retained)
- `.kleene/review-results/underdy-2e772e6-resumed/` (resumed review and provenance)

## Shipped in main

- [x] Model classifier for `chat`, `work`, `explore`, `review`, `audit`, and `fix`;
  follow-up questions use conversation history instead of repeating a review
  (`072048c`, `0e9924d`). The explicit typed `task` planner and some in-flow hints
  still use rules; automatic routing must not be confused with those mechanisms.
- [x] Immediate connection errors and a background terminal connectivity check;
  the old ten-minute unreachable-endpoint retry loop is gone. Kleene uses the
  configured endpoint; starting its SSH tunnel remains an external operation.
- [x] Collapsed multiline paste, expansion for editing, latest-reasoning display,
  named background agents, waiting/progress output, and actual per-agent effort
  in the terminal footer.
- [x] Native effort values passed to the server without a silent mapping.
  Classification and planned execution use `none`; plan creation uses `medium`;
  unsplit review uses `max`, bounded review parts and report validation use `low`;
  schema repair uses `none`. See the [current policy](README.md#configuration).
- [x] Review analysis allowance of 32,768 output tokens in a 65,536-token context;
  review children have a 60-minute deadline with cancellation propagation
  (`7f54598`). These are ceilings, not target durations.
- [x] Shared planning for review, work, fix, and exploration: model proposes goals;
  engine validates coverage, dependencies and access; isolated agents execute;
  parent verifies and merges (`46b423d`, `934391b`). Overlapping/dependent writers
  are combined conservatively; ordered writers consuming predecessor patches
  are not implemented.
- [x] Changed helper context, bounded evidence fetching, reasoning-enabled report
  validation, exact JSON report-envelope support, and prevention of invented
  findings when a completed draft explicitly reports none (`934391b`).
- [x] Shared-hunk candidates are forwarded as unverified proposals to the parent;
  source-line ranges avoid fragile quoted-code JSON (`0d86608`). Ranges up to
  60 shown lines are verified completely before citation shortening (`2e772e6`).
- [x] Python bytecode stays outside protected project source in every spawned
  process; benchmark protection remains unchanged (`67ec9f9`).
- [x] Open-source README, architecture and flow diagrams, contribution guidance,
  Apache-2.0 license, and [ADRs](docs/adr/README.md).
- [x] Session resume, file/symbol mentions, direct shell commands, checkpoints and
  rewind, project instructions, saved permissions, diagnostics, hooks, custom
  commands, MCP client/server, opt-in web fetch, and background processes.
- [x] Parallel edit sampling with checked isolated candidates. The current fix
  flow requests four samples after its first call; this is no longer an empty
  integration point.
- [x] Typed subprocess stages, verification obligations, isolated changing units,
  task catalog, recoverable task commits and authority checks. The P1–P5 and
  reliability branches have been merged; they are not outstanding draft PRs.

## Acceptance and engineering backlog

### Quality gates

- [ ] Fresh unseen comparative evaluation after freezing the candidate and
  protocol. Repeated `synthetic-test` runs diagnose regressions on an exposed set.
- [ ] P0 paired quality/performance gates and complete interruption/recovery
  scenarios. The historical P0 and frozen P5 failures remain failures.
- [ ] Broad P1 test-writing/verification acceptance; a one-task probe is insufficient.
- [ ] Broad P2 parallel quality/performance acceptance, including shared context,
  cancellation, incomplete children, overlapping writes and dependency cycles.
- [ ] Broad P3 task-type coverage and mechanism ablations. A required architecture
  does not by itself establish comparative quality.
- [ ] Structure checks for refactors with structural requirements; additional
  targeted verification for candidates whose existing tests are inconclusive.

### Context and model efficiency

- [ ] Observation masking beyond budget-driven stubs and a harness-owned plan
  reintroduced as needed; target notes are only the initial mechanism.
- [ ] General feature development through a generated target test before editing;
  retain mutation evidence and do not confuse existing fix reproduction with
  acceptance of this broader feature workflow.
- [ ] Measure context ranking beyond current failure-guided source selection,
  path-dependency filtering and identifier BM25; evaluate embeddings only if
  measurements identify a retrieval problem.
- [ ] A useful symbol-level repository map beyond manifest/directory summaries.
- [ ] Compare edit formats on real failure cases if edit application becomes the
  bottleneck; do not assume a format change fixes a model that never attempts edits.
- [ ] Handoff to a configured stronger model/provider after repeated failure.
  Current exhausted runs report incomplete/stuck.

### Platform and integration

- [ ] Linux OS-level command isolation and broader opaque-process authority
  enforcement. The existing optional sandbox is macOS-specific.
- [ ] Real Underdy MCP integration and embedding (`kleene run --json` first,
  then `kleene-core`); stub/MCP self-tests do not establish this integration.
- [ ] Web search provider if required; current optional web capability is fetch.
- [ ] Shell-originated file changes in rewind/checkpoint recovery; current rewind
  tracks changes made through Kleene's edit operations.

## Current limitations

- SLM review candidates can still contain unsupported claims; source citations
  alone are not semantic proof. Parent validation and independent quality checks
  remain necessary.
- Parallel requests share one inference server. Loaded benchmark timings are not
  measurements of isolated interactive latency.
- A stopped child prevents parent success; completion cannot hide missing branches.
- The model can still re-read source already supplied in context.
- Shift+Enter depends on terminal keyboard-protocol support; `\`+Enter,
  Alt+Enter and Ctrl+J remain alternatives.

## Historical comparative results

See [bench/REPORT.md](bench/REPORT.md) and
[the subprocess plan](docs/design/subprocess-catalog-plan.md) for protocols,
retained failures and detailed evidence. These results are not replaced by the
current single-client regression passes.

| Evaluation | Recorded result | Acceptance |
| --- | --- | --- |
| First complete P0 pair | Baseline 29/39, candidate 25/39 | Quality and p95 gates failed |
| Frozen P5 | Main 65/69, catalog 59/69 | Quality gate failed |
| Uncontended P5 timing | p50 9.0 → 16.8 s; p95 47.1 → 33.6 s | Median-time gate failed |
| Post-P5 reliability replay | Corrected candidate 67/69 versus 61/69 | Exposed-set diagnosis; one false done remained |

No new OpenCode comparison or stronger-provider handoff is claimed. Further
external OpenCode execution was cancelled at the user's request.
