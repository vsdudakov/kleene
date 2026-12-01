# Tasks

What kleene still needs, in the order it is worked on. A task moves to **Done** with the commit that finished it.

## In progress

- **Making the small model edit** (`docs/research-small-model-harness.md`), measured on dev one change at a time (rounds in `bench/REPORT.md`), then test once:
  - [x] classify the no_edit runs from the run logs (16 of 20 were the harness: a fix that stopped because the visible check passed, a new test file refused); continuation on truncation, text tool-call rescue and argument repair (no truncated or malformed reply was seen)
  - [x] a fix whose check passes still does the task; chat and work run the check after changes
  - [x] new test files may be written; a file the run wrote is its own to edit
  - [x] the ladder on calls since the last edit: a named target, then only the edit tools, then stop
  - [x] mutants for tests written on request (the generated-test check for test-writing tasks)
  - [x] localization by the task's words (BM25 over identifiers) where nothing names a place
  - [x] diverse samples (a different file to look at first for each), four in the fix flow; samples=1 if they do not win
  - [x] effort per state (low for the fix flow's edits)
  - [x] whitespace-tolerant edit apply; trajectories of passing runs kept for later fine-tuning
  - [ ] observation masking beyond the budget-driven stubs; a harness-held plan re-injected each turn (the target note is the first piece)
  - [ ] features through a generated target test before the edit loop

## Next: daily-use gaps against Claude Code

1. [x] **Session resume.** (`cba46ac`) Conversations kept in `.kleene/sessions/<id>.jsonl`; `kleene -c` continues the last, `kleene -r` and `/resume` pick one. The prefix is rebuilt identically so the cache still hits.
2. [x] **`@file` and `@symbol` mentions** (`fcabe76`) with fuzzy autocomplete (git ls-files, ast-index symbols); the harness attaches what is mentioned before the model call.
3. [x] **`!command`** (`fcabe76`): runs in the project without the model; command and trimmed output join the conversation.
4. [x] **`/rewind`** (`d74fcfe`) (and Esc Esc on an empty input): a checkpoint per user turn; restore code, conversation or both; never touches files kleene did not change.
5. [x] **Project instructions** (`99b31a9`). Underdy's CLAUDE.md (46 KB) becomes a 5,991-character section: every heading and the start of each section, with a note to read the file.: `CLAUDE.md` and `AGENTS.md` from the repo root and the cwd's ancestors, plus `~/.config/kleene/AGENTS.md`, in the stable prefix within a budget (long files by headings and section starts). Checked on Underdy's CLAUDE.md.
6. [x] **Saved permissions** (`9c4b226`): `allow`/`deny` rules in `.kleene/settings.json` and `~/.config/kleene/settings.json` (`Shell(cargo test:*)`, `Edit(src/**)`, …); "don't ask again" writes an allow rule; deny wins; `/permissions` lists them.
7. [x] **Diagnostics after edits** (`2dbb471`) in every flow: the fastest check for the touched files (`cargo check -p`, `tsc --noEmit -p`, `ruff`/`pyright`), only their errors fed back, time-capped and skipped while one is running.

## Then: measure on a real repository, then optimise what it shows

Every number so far comes from three toy projects of 2–3 files. These come after the seven gaps above, in this order; 3–8 are ranked by what 1 and 2 show, not done blindly.

1. [x] **A bench from a real large repository's history.** `bench/underdy.toml`: 15 real fix commits of `core`/`shared` (tests run without a database), each with its code undone by `bench/underdy/revert_fix.py` and its tests kept; pass = the check passes and only files of the real fix changed. Results below. 10–20 tasks from Underdy's git history (150K+ lines): take a real fix commit, check out its parent with the fix reverted, give the task (the commit message or the failing test) and the narrow check its tests imply; pass = the check passes and the diff touches the same files. `kleene bench` runs it; report pass rate, time, model calls, tokens, where context gathering missed. Keep the task list in the repo (`bench/underdy.toml`), with the repository path configurable.
2. [x] **Prove the prefix cache hits.** Done: each call's time to first token, prompt and cached tokens are in the run log (`model_usage`). Findings below under Decisions (cache). Record time to first token and prompt tokens per model call in the run log; show cache hit/miss (engine-reported cached tokens if gr8 returns them, else TTFT against prompt size). Find what changes the prefix between calls (OpenCode's calls had ~0.7s TTFT where the recipe says 0.2–0.4s cached) and fix it.
3. [x] **Several edit variants, choose by the check** (`--samples N`; numbers below) (`samples = N`): N parallel variants (gr8 serves 24 sessions), keep the first whose edit passes; measure quality and time against N=1.
4. [x] **Constrained output** — measured: gr8 honours `tool_choice: "required"` (forces a call, but does not enforce the argument schema: a forced `edit` came without `path`) and `response_format: json_schema` (output matched the schema); naming one tool gave arguments that were not JSON. Used: rules may set `require_tool`; the fix flow does when it pushes for an edit. Arguments stay validated by the harness. Check whether gr8 supports JSON-schema/grammar-constrained decoding or strict tool-call schemas; if so, constrain tool calls (an edit without a path cannot be produced); else validate and repair in the harness.
5. [ ] **Edit format chosen by measurement** — not done: the bench's failures are a model that never edits (reads and searches to its turn limit), not edits that fail to apply; the format is not what limits it yet.: exact search/replace (today) vs rewriting a whole function/symbol (located through ast-index) vs a unified diff; per model, on the real-repo bench.
6. [~] **Context ranking for large repos** — partly: a large file is shown around the failure, the failing test and the definitions it calls (not from its top), and definitions come only from the failing crate and its path dependencies (cross-crate namesakes cost 3/15 → 1/15). BM25/embeddings not done.: beyond errors, imports and calls — rank candidate files/symbols by keyword (BM25 over identifiers/paths) and, if it pays, local embeddings; within the budget.
7. [ ] **Repo map from the code index** — not done: `ast-index map` gives directories with symbol-kind counts, no more than the manifest-based map (workspace members → packages) already gives. (`ast-index map`, top modules and their key symbols) instead of directories with file counts (also listed under Seams).
8. [ ] **Handoff to a stronger model** — not done (no second provider to hand to here); a stuck run still stops and says so. when the flow ends stuck: pass the task, the gathered context and what was tried to a configured stronger provider, or to the person (also listed under Seams).

## Later

- [x] **Sandbox for commands** (`--sandbox`, macOS `sandbox-exec`; on other systems commands run as they are — Linux namespaces not done). Claude Code and Codex isolate commands at the OS level; kleene has only its own permission gate, the main risk with code it did not write. macOS `sandbox-exec` profile / Linux namespaces (bubblewrap or landlock), writes limited to the project and temp, network off unless allowed.
- [x] **Hooks**: user commands before and after tool calls and at turn end (e.g. format after an edit), configured in settings, with their output shown and able to block a call.
- [x] **Custom commands and skills** from markdown files (`.kleene/commands/*.md`, `~/.config/kleene/commands/`), e.g. `/commit`, `/deploy`, with arguments; a skill may name its flow.
- [x] **MCP** (client tested against a stub server and against `kleene mcp`; not against `underdy-server mcp`, which needs a running Underdy): an `mcp` ToolProvider (stdio JSON-RPC client, e.g. `underdy-server mcp`) and `kleene mcp` serving code_index and memory. The seam is in the core already.
- [x] **Web** (`fetch` only, off unless `--web`; no search: there is no search API to call without a key): fetch a page as text and search, as tools the registry can offer, off by default.
- [x] **Background processes**: start a long-running command (a dev server), follow its output, stop it; output on request, not in every turn.
- [x] **Task list on screen**: the model's plan as a checklist it ticks off, shown above the input, kept by the harness rather than in the answer text.

## Seams to fill

- [ ] **`samples = N`**: run N variants in parallel (gr8 serves 24 sessions) and keep the first whose edit passes the check. The field is read and validated; one sample runs today.
- [ ] **Handoff** to a stronger model or provider after repeated failure; today it stops as stuck and says so.
- [ ] **Repo map from the code index** (`ast-index map`) instead of top-level directories with file counts.
- [x] **Checkpoints on disk**: a session's turns (files before each turn) are kept in `.kleene/sessions/<id>.turns.json` (`d74fcfe`).

## Known issues

- The model sometimes reads a file already shown in its context (e.g. a compound `ls src && cat Cargo.toml`), wasting a turn.
- Ctrl+R affects only answers printed after it is pressed.
- Shift+Enter needs a terminal with the keyboard enhancement protocol; `\`+Enter, Alt+Enter and Ctrl+J always work.

## Later still: Underdy

- [ ] Run `kleene-core` as a model engine for an Underdy skill run: first as a process (`kleene run --json`), then linked as a library; Underdy's tools through the MCP provider; the run's report ending with `Outcome:`.

## Benchmarks

- [x] **`kleene-bench`**: runners for kleene (in process, as a binary), OpenCode, Claude Code and Codex; suites in TOML; hidden grading; Wilson intervals, pass@k, comparisons beyond the noise, reports and a gate. The synthetic suites (45 tasks, dev and test splits) replace the bench of a real repository's history, which was removed at the user's request.

## Done

- [x] **Measurement and completion package**: every sampled answer counted, measured and logged, checks of candidates side by side, identical patches once (`71180e8`); trajectories only on independent success, with source, once each (`1d46d1e`); completion criteria per kind of work in the flows — a reproducing test failing on an assertion for behaviour the check misses, the tree's state for operations, cited code for reviews (`78896cb`); a model profile in the settings (`4a637a0`); an adaptive candidate budget (`40f69b1`); `kleene-bench pair`/`paired` with a bootstrap over tasks, p50/p95, tokens per success and a failure taxonomy (`3e58d73`). Not done: a structure check for refactors that state one, and "extra targeted checks" for ambiguous candidates.
- [x] **UI**: the tray's main row (0) and the conversation in view marked; queued messages shown above the input, sent in order after the turn or an interruption, the last one back with ↑ (`4518eb3`).
- [x] **Reviews and operations from real use**: a review's `Need:` is resolved by kind and strings are searched as exact text, "absent" said only when every search found nothing (`9e263c4`); added table entries and config keys are shown where their keys are used (`186334a`); the review prompt forbids unproved absence and uncited test risks (`612449b`); operations (update to main, merge, build, clean the tree) keep their shell and are not pushed into edits, and get no word-related files (`91667b9`, `eaefb31`, `74b016c`); the bench gained a translation-table review and two operation tasks in dev (`c7b3311`, `388bc4b`).
- [x] **Tests may be added to an existing test file** (`3b8b2b9`): an edit that keeps every line of the file, unchanged and in order, is applied in any flow; changing, moving or deleting a line is refused ("you may add tests to <file>, not change existing ones"); `--protect` globs stay whole and the bench's tamper check still catches a changed protected test. Found with it on the bench: after a change, six calls without an edit now run the check instead of forcing edits (`9a3c126`), and a shell command can no longer change a `--protect` file — it is put back after the command (`17e6031`).
- [x] **Second review: four findings fixed and two requests**, each with a test that failed first:
  - a sampled edit's path goes through the edit tool's own containment check (relative, no `..`, links resolved inside the copy), so a sample never writes outside its copy (`7596884`);
  - a line break outside quotes splits a shell command like `;`, so `echo ok` then `touch marker` asks (`e8ddd50`);
  - mutants run only in a copy of the project and only on files the gate lets the model edit without asking and no `--protect` glob holds (`cdcd7ac`; the test also showed a backticked name was dropped when a named path contained it, `ade6a28`);
  - only the configured check, run word for word, sets `check.passes`/`check.fails` (`e5e4c59`);
  - `sed` that only prints is read-only (`914a86a`);
  - the model can ask for a background agent in chat with `start_agent` and read its result with `agent_result`, decided and started by the harness (`6dd54b5`).
- [x] **Five review findings fixed**, each with a test that failed first: substitutions inside double quotes (`echo "$(touch x)"`), `${…}`, `$'…'`, heredocs and escapes no longer pass as read-only commands (`e3cc43c`); sampled edits are tried only where the gate allows them silently and in a copy of the project, never in it (`33b248e`); a saved allow rule no longer lifts plan mode, a read-only step or a unit's files — one precedence: restrictions, deny rules, mode, allow rules, question (`994775a`); a change forgets the last check, so chat and work end done only with a check after the last change (`24e5bc6`); a command's deadline and interrupt hold while its output drains, and what it left running is stopped (`f3085f8`).
- [x] **Automatic parallelism** (`7c1b7a5`, then "split only when one call cannot hold it"). Review groups of a large diff, fix clusters of failures with narrowed checks, planned work units (`/run work`); child agents with per-file write leases taken at the first change; the decision shown as one line. Measured on `bench/projects` (2 runs each, real model): with everything fitting one call, parallel units were slower — fix-two 3.9 s / 2 calls vs 3.3 s / 1 call sequential, review-big 18.5 s / 3 calls vs 14.3 s / 1 call — so the harness now splits only when the gathered context does not fit one call (see Decisions). All runs correct both ways.

## Decisions

Taken without asking (the user approved deciding defaults); each can be changed.

- **slm is now Kleene** (`(k)*`, the Kleene star: a loop of small steps repeated until the check passes). Crates `kleene-core`, `kleene`, `kleene-bench`; folders `~/.config/kleene/` and `.kleene/`, moved from the old names at the first start where only the old one exists (said once, in the header or on stderr); `KLEENE_BASE_URL`/`KLEENE_MODEL`, with `SLM_*` read when they are not set. Hooks see `KLEENE_TOOL`/`KLEENE_TITLE`/`KLEENE_FILE` only (no hook outside this repository used the old names). The bench's agents are `kleene`, `kleene-process`; results recorded before the rename keep the name `slm`. The Python prototype (`slm.py`) is removed.
- **Split only when one call cannot hold the work.** Measured: a single call that sees everything beats parallel calls that each see a part (above). The gain rule `(units − 1) × unit_secs > overhead_secs` still applies on top.
- **The write lease is taken at a run's first change**, not at its start: a run that only reads, or hands its work to units, never blocks others. A parent that already edited and then delegates would deadlock its units; no built-in flow does that (edits come after the split).
- **The model client waits for an unreachable endpoint** up to 10 minutes (40 × 15 s), interruptibly, instead of failing the run: the endpoint is behind a reconnecting tunnel.
- **Review effort is `medium`**: on the planted bugs it found every one in one call; `high` found them too, about twice as slowly (rust 62.6 s vs 28 s).
- **`@` completion lists `git ls-files`** (read at the first `@`); symbols are resolved by the harness when the message names `@Name`, not completed (completion would need an index query per keystroke).
- **`!command` output joins the next chat message** (its last 60 lines), not the conversation at once, so the conversation stays a strict user/assistant alternation and the prefix is untouched.
- **Kept sessions live in `.kleene/sessions/`** (`<id>.jsonl`: a description line, then one message per line; `<id>.turns.json` for `/rewind`). The system prompt is not kept: it is rebuilt on resume exactly as for a new session.
- **`/rewind` restores only files a turn changed through kleene's edits**, from the run's own record of them; a file the person changed afterwards is overwritten only if kleene had changed it in a rewound turn. Shell commands' changes are not tracked.
- **"Don't ask again" for a command writes `Shell(<exact command>)`** to `.kleene/settings.json`; edits keep the session-only "allow all edits" (no rule written).
- **Diagnostics run only in model states that ask for them** (`diagnostics = true`: chat and work); the fix flow runs its own check after every edit anyway. Python uses `ruff` when installed, else `py_compile` (no pyright: not installed here). Time cap 90 s.
- **Cache (measured on gr8, `model_usage` in run logs).** The system prompt and tools (~1,850 tokens) hit across sessions; a later call in a turn hits everything up to its previous prompt (e.g. 2,546 of 2,547), except the assistant message just generated (it is re-read once). TTFT: ~0.3–0.4 s cached vs ~0.75–1.1 s for ~2K uncached tokens. Two things break it: (1) **changing `reasoning_effort`** — the engine renders it after the system prompt, so a change re-reads the conversation (1,829-token prompt: 1,828 cached at the same effort, 1,536 after a change); the chat flow no longer drops to `low` after a passing check, and escalates to `high` only after a failure; (2) **replaying reasoning** with tool-calling replies (`--replay-reasoning`) made hits worse (2,240–2,432 of ~2,700 vs 2,546) — reasoning stays out of the history.
- **Hooks are plain command lists** per event (`before_tool`, `after_edit`, `turn_end`) in the settings files, with `KLEENE_TOOL`, `KLEENE_TITLE`, `KLEENE_FILE` in their environment; no per-tool matchers (a hook can test `$KLEENE_TOOL` itself).
- **MCP tools are offered in chat and work** through the pattern `*__*` in the flows' tool lists (flows may name tools by glob now); an MCP tool marked read-only needs no permission, any other asks like a command.
- **The sandbox is opt-in** (`--sandbox`): writes allowed in the project, temp, `~/.cargo`, `~/.npm`, `~/.cache`, `~/Library/Caches`; network off unless `--web`. Harness checks are not sandboxed (they are the person's commands).
- **A run whose thread panics ends as failed** (an `Agents` member whose channel closed), so a bench or a headless run never waits forever.

## Underdy fix bench (15 tasks, gr8 inkling-2-mini)

| round | change | passed | mean time |
|---|---|---|---|
| baseline | file heads in context | 0/7 (crashed at task 8: a read with end < start, fixed) | — |
| 1 | a large file shown around the failure, its test and the definitions it calls | 3/15 | ~30 s |
| 2 | + definitions from every crate, push to edit after 4 calls | 1/15 | ~38 s |
| 3 | definitions from the crate and its path dependencies (2 runs each) | 4/30 | 42 s |
| 4 | + `--samples 3` only when the first answer edits | 6/30 | 42 s |
| 5 | + `tool_choice: required` when pushing for an edit (samples still edit-only) | 5/30 | 29 s |
| 6 | + `--samples 3` on every call | 10/30 | 62 s |
| 7 | shipped default: samples = 3 from the second call on | 10/30 | 57 s |

What fails: the model reads and searches until the turn limit (8) without editing; the commit subjects describe features, so the task is closer to "implement" than "fix". Samples help most (a passing answer among three). The toy bench stays at 9/9 (py 5.3 s, rust 4.4 s, ts 10.6 s) with samples only from the second call on.
- **The fix flow asks three answers at once from its second call on** (`samples = 3` in `fix.toml`): on the Underdy bench this doubled passes (4/30 → 10/30); on the first call it would cost easy fixes 2× time for nothing (measured: toy bench 9.8–16.6 s vs 4.4–5.3 s), so the first call stays single.

## Subprocess delivery (approved v4 plan)

Scope: A0–P5, in order. Implementation checkboxes do not imply comparative acceptance. Do not mark acceptance without its evidence.
Implementation uses ordinary branches in the main repository (no linked worktrees). The baseline `fix` remains
available; the candidate is `fix-pipeline`. See ARCHITECTURE.md and
`docs/design/subprocess-catalog-plan.md` for the contracts and acceptance gates.

- [x] Correct the plan: historical/current evidence, recoverable snapshots,
  explicit output bindings, independent execution/relevance, partial audits,
  explicit finding resolution and cost accounting across failed attempts.
- [x] A0: audit development benchmark and contemporaneous fix baseline, ≥3 runs/task.
- [x] P0 implementation: sequential pipeline; typed immutable records and explicit ports;
  accepted specs; snapshots; success gate; shared budgets; durable evidence.
- [ ] P0 acceptance: paired development gates and interruption scenarios all pass.
- [x] P1 implementation: test-write, classified verification/recovery and finding repair.
- [x] P2 implementation: isolated branch workspaces/build output, deterministic ForEach,
  then changing branches, bulk-edit and serial merge with aggregate verification.
- [x] P3 implementation: intake/router, plan preview, remaining templates, refactor, required docs,
  narrow environment recipes; end-to-end development measurements and ablations.
- [x] P4 implementation: task-owned commit tree, intent journal, conflict-aware crash recovery;
  common local/remote authority enforcement.
- [ ] P5: frozen held-out comparison with original Kleene and OpenCode.

P0 is experimental until every gate passes. Missing results are not a pass.
On 2026-12-01 the user authorized continuing P1–P5 implementation without waiting
for P0 acceptance; acceptance results must still be reported independently.

Current implementation evidence (2026-12-01):

- A0 audit: 9/9; `bench/results/20261201-1045-audit-dev-a0-r1.jsonl`.
- First complete P0 pair: baseline 29/39, candidate 25/39. The quality and p95 gates **failed**.
  Log-based status accounting finds five false done on each side; the initial
  taxonomy-based calculation missed one baseline case with no edits. Report:
  `bench/results/20261201-1047-pipeline-dev-p0-r1.paired.md`.
- The implementation remains opt-in. No P1–P5 acceptance is claimed.
- The follow-up candidate adds a permission-gated additional check command,
  preserving the original mandatory check, and fixes root Cargo package
  localization. The benchmark tasks, grading and protection masks are unchanged.
- Language services are injected into gathering, BM25, literals, import traversal,
  diagnostics and the session's project description. Each concrete adapter has
  its own module. Java has build discovery only; Go/Kotlin/Ruby only lexical
  source discovery until their adapters implement additional capabilities.
- Common subprocess contracts and the bounded TOML FSM are implemented and
  tested. The existing engine still drives top-level user tasks; the P0 bridge
  publishes evidence through the checked subprocess protocol. Whole-task
  planning, isolated changing agents and merging are not implemented by that bridge.

- Follow-up P0 pair `p0-r2` was interrupted when the local model endpoint became
  unavailable (29 baseline and 23 candidate runs logged). It is **not** an
  acceptance result; see `bench/results/p0-r2-status.json`.
- Latest local verification: 294 tests pass; workspace clippy with `-D warnings`
  passes. Regression coverage includes literal check arguments, verification
  after the last allowed model call, bounded reproduction, stable progress
  accounting, generated-source mapping and baseline artifact publication.
- The next candidate retains the same tasks and grading. Its additional checks
  use literal program arguments; reproduction has an explicit model role and a
  bounded decision step. Contract definitions are checked at registration;
  historical outputs explicitly identify their retained snapshot.

P1 implementation started on `codex/p1-verified-subprocesses` (draft PR):

- [x] Verification reports name the template's complete obligation set and concrete
  run IDs; missing, duplicate, stale, interrupted and foreign-environment passes
  cannot complete a task.
- [x] Classify regression, environment, external and inconclusive check failures;
  the fix FSM asks for input for infrastructure failures with a bounded retry.
- [x] Dedicated test-writing acceptance with mutation evidence.
- [x] Review finding reproduction/repair, bounded fallback, fresh re-review and retained checks.
- [x] P1 test-writing development probe: 3/3 per side on one task; details in bench/REPORT.md.
- [ ] Broad P1 quality acceptance (the one-task probe is insufficient).


P2 implementation on `codex/p2-isolated-branches`, based on P1:

- [x] Private branch workspaces/build output; baseline and file-scope enforcement.
- [x] Permission-gated serial publication, conflict/partial outcomes, aggregate checks.
- [x] Independent writer limit, cancellation propagation, retained branch evidence.
- [x] Deterministic ForEach and bulk patch preparation API.
- [x] End-to-end delegated-plan test; 267 tests and Clippy pass.
- [x] One-vs-two-writer development probe: 3/3 on each side after the cache fix.
- [ ] Broad parallel quality/performance acceptance; one dev task is insufficient.


P3 implementation on `codex/p3-task-catalog`, based on P2:

- [x] `task` and `task-plan`, deterministic/schema-bound classification and explicit uncertainties.
- [x] Versioned catalog templates on the shared typed FSM; source shown; required-stage checks.
- [x] Retained verification obligations, read-only task restrictions and bounded task budgets.
- [x] Refactor, requested documentation, narrow offline environment recipe and routed literal bulk edits.
- [x] Optional adapter registry/routes for any subprocess; local default, no external CLI implementation.
- [x] Integration tests for routing, plan mode, clarification, adapter dispatch, bulk publication and refusal.
- [x] 279 workspace tests; strict Clippy passes.
- [x] Paired Python development probe versus `fix-pipeline`: 10/12 vs 11/12;
  p50 6.7 vs 15.7 s; tokens/success 8.3K vs 24.7K. No performance acceptance;
  four task clusters are insufficient for a broad quality claim. See bench/REPORT.md.
- [ ] Broad task-type acceptance and mechanism ablations (not established by the probe).

P1 and P2 draft PRs have passing Linux/macOS tests, format/Clippy, workflow lint
and development fixture validation. Comparative acceptance remains separate.


P4 implementation on `codex/p4-recoverable-commit`, based on P3:

- [x] Explicit `task-commit` stage; private task index and exact commit-tree verification.
- [x] Durable intent, commit object recording, compare-and-swap reference publication.
- [x] `recover-commit`; owned-index reconciliation; conflicts preserve foreign work and locks.
- [x] Tests for all four action/record interruption boundaries without duplicate commits.
- [x] Preserve unrelated staged/unstaged changes; refuse overlapping or changed task inputs.
- [x] Shared authority interface and distinct publication grants; host control-file protection.
- [x] Full workspace: 291 tests pass. Strict Clippy checked separately.
- [ ] General opaque-process authority enforcement across operating systems remains limited by the existing sandbox.

P3 is an accepted, required architecture, not an optional experiment. Before the
P5 freeze, optimize its implementation on dev tasks. The P3 probe exposed internal
`.kleene/runs` artifacts entering review context; remove that accidental context,
retain review/check obligations, and remeasure the same paired tasks.


P5 development/evaluation on `codex/p5-evaluation`, based on P4:

- [x] Exclude internal journals/generated untracked trees from review while retaining new source.
- [x] Frozen process-binary selection and SHA-256 recording; explicit OpenCode model override.
- [x] Paired context correction probe: 10/12 vs 11/12, p50 13.4 vs 10.8 s,
  tokens/success 25.7K vs 8.3K; p95 unchanged. Four dev tasks, no broad quality claim.
- [x] Full dev smoke: 19/25; retain all six failures and the one false `done`.
- [x] Separate repository investigations from essential user decisions in planner schema.
- [x] Whole-word English intent rules; retain explicit test-writing/implementation/explanation intent.
- [x] 294 workspace tests and strict Clippy pass.
- [x] Repeat affected development scenarios, freeze candidate and protocol.
- [x] Frozen quality comparison: main 65/69 versus catalog 59/69; OpenCode
  build 62/69 versus lean 61/69. Quality gate failed; published without retuning.
- [x] Complete uncontended Kleene timing: p50 9.0 → 16.8 s, p95 47.1 → 33.6 s;
  initial catalog remains outside quality/median-time gates.
- [x] Further OpenCode execution cancelled by user; its partial serial run is excluded.
- [x] Publish results, limitations and failed acceptance status in the stacked P5 PR.


Post-P5 reliability corrections on `codex/p6-subprocess-reliability`, based on P5:

- [x] Normalize text tool-call `args` through existing tool and finding validation.
- [x] Preserve file provenance when reading line ranges.
- [x] Reserve bounded review reporting and test-writing decision states.
- [x] Separate test-writing instructions from generic chat/tool instructions.
- [x] Reject generated probe runtime errors as assertion reproduction evidence.
- [x] Language-specific Node mutation failure recognition and retained diagnostics.
- [x] Remove arithmetic-example anchoring; retain the full stated requirement in fix instructions.
- [x] Corrected-candidate replay: 67/69 versus 61/69, tokens/success 6,246 versus 7,579.
  One false done remains; exposed-set diagnostics, not new held-out acceptance.
- [x] Follow-up publication-word fix (51074c4); targeted regression, strict Clippy,
  optimized build. Separate affected-task probe: 3/3; full CI green.
  This follow-up is not included in the 67/69 replay.
- [ ] Fresh unseen evaluation is still needed for a new acceptance claim.
