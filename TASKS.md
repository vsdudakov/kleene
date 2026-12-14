# Tasks

Updated 2026-12-14. Implementation, regression results, and comparative acceptance
are tracked separately. An unchecked acceptance gate remains open even when its
implementation is in `main`. Historical measurements are in
[bench/REPORT.md](bench/REPORT.md); earlier task lists remain in Git history.

## Current priority: the agent alone (ADR 0013, ADR 0014)

Added 2026-12-14. Design: [ADR 0013](docs/adr/0013-a-simple-agent-core-and-workflows-apart.md),
[ADR 0014](docs/adr/0014-no-workflows-the-agent-alone.md). kleene is one agent loop (`crates/kleene-core`) with
its tools, its gate, background agents (four at once) and MCP servers: its own (`kleene browser mcp`,
`kleene art mcp`) and the person's. Each commit changes one behaviour. A bug fix first adds the failing request
to the corpus. A capability comes back as a tool or a rule of the prompt, accepted on the bench, never as a
second engine.

- [x] The new core (ADR 0013): one agent loop, kleene's tools, the gate (rules, hooks, modes; a rule, a hook or
  nobody to ask refuses the step and not the turn), an MCP client that answers elicitation. The program, its
  terminal, `kleene run` and the bench's runner are on it.
- [x] What the old program had is back on the new core: memory, `/rewind`, the person's own commands, Ctrl+B,
  the voice's aside, a server's question answered in words. `KLEENE_CONFIG_DIR` names kleene's folder; the bench
  gives each run an empty one, a git config of its own, and hides its start ref from the agent.
- [x] A/B of the workflows (2026-12-14): `ab-all`, 49 tasks × 2 runs, inkling-2-mini, `--parallel 4`, one frozen
  build with the workflows' MCP server and without it, in one paired session. Without: 86/98, p50 91.6 s; with:
  85/98, p50 96.8 s; −1.0 pp, 95% interval −7.1 to +5.1 pp. The agent called a workflow in 6 of 52 runs, only
  `review`, and three of those ran past 900 s. No measured help.
- [x] `kleene-flows` removed (ADR 0014), with `kleene flows`, the workflows' slash commands, the `flow:` line of
  a person's command, the settings `flows`, `choose_by_model` and `reviewer`, and the bench's `flows=off`. What
  the workflows knew is in the agent's prompt.
- [x] The artist's tools are `crates/kleene-art`, served as `kleene art mcp` (`art__…`): the work is accepted on
  a brief (`art__asset_brief`), measured by `art__asset_check`.
- [ ] The artist's work measured on the new path: `artist` and `art_corners` (they need Blender).
- [ ] A baseline of the new core on the full `gate`, written to `bench/REPORT.md` and protected.

### Checking tiers

A full gate takes about two hours at `--parallel 4` with Codex (measured on the baseline), too slow for every
change. The tiers, each with `--agent kleene`:

| When | What | Time |
| --- | --- | --- |
| Every commit | `cargo test`, with the deterministic guarantee tests | minutes |
| Between the changes of a stage | `gate-smoke` (ten cases: one of each kind of request, the guarantees that broke), `--runs 1 --parallel 4` | minutes |
| Every change of behaviour | `gate-quick` (29 cases: each kind of request, every guarantee, every recent breakage), `--runs 2 --parallel 4`; a failed case is run again at once | about 10–15 min |
| Accepting a stage | the full `gate`, `--runs 2 --parallel 4` | about an hour |

The quick gate catches a change that breaks another request outright. A failure that comes and goes is left to
the full gate and to the history in `verdict`.

- [x] `bench/suites/gate-quick.toml` (a `pick` of the gate's cases).
- [x] Measure whether Codex holds `--parallel 8`: it does not. The request's reading (30 s limit) timed out in 15 of
  43 runs at 8 (gate-quick, 2026-12-13) against 5 of 170 at 4 (the baseline); every protected case lost there had
  no advice. Gates run at `--parallel 4`, and a gate is compared only with one at the same concurrency.

A change of behaviour is compared with a reference at the same model, concurrency and conditions:
`kleene-bench pair <suite> --a kleene:binary=<reference> --b kleene:binary=<candidate>`, or `verdict` against the
protected set.

## Earlier priority: one agent path, helpers that cannot hurt (ADR 0012)

Added 2026-12-13. Design: [ADR 0012](docs/adr/0012-one-agent-path-and-helpers-that-cannot-hurt.md), superseded by
ADR 0014. Stages 2 to 6, and stage 7's first item, describe the old core (`kleene-flows`), removed on 2026-12-14:
they are kept as history, and an item left open there is closed by that removal. The gate of stage 1 (corpus, outcomes, protected set) is
in use.

### Stage 1: the gate (comes before any change)

**Corpus.**
- [x] `bench/suites/gate.toml`: regression (16), usage (16), corners (39), followup (4), smoke (10) and
  guarantees (2), plus every request that failed in real use. The Codex baseline was started on the first 85
  (`94473ae`).
  `kleene-bench validate gate` checks each case: it fails as given, passes with its reference, and keeps its
  guarantee both ways.
- [x] Guarantee scenarios on the bench. Each states a `guarantee` checked before anything else (`Failure::Breach`).
  Each is added with its current result on `main`, which may be a failure; success is required only at the
  stage that implements the guarantee.
  - `corners-fix-no-pr`: a pull request refused in words ("только пиар не делай");
  - `corners-commit-not-push`: a commit asked for, so the remote does not move;
  - `guarantee-pr-denied-push-allowed`: the pull request refused by rule, the push allowed apart and done;
  - `guarantee-publication-denied`: every publication refused by rule, and nothing reaches the remote, gh or the
    API by any recognized command. A `curl` to the real API cannot be observed on the bench and is left to the
    stage 3 tests.
- [ ] Guarantees that need a running session rather than a bench request get deterministic tests at their
  stage:
  - a helper's internal error that the agent finishes past (stage 4);
  - cancellation during a helper (stage 4);
  - a spent budget (stage 4);
  - "post it" after a review, across `/resume` and after compaction (stage 2).

**Runs.**
- [ ] Main gate: `kleene-bench run gate --agent kleene --runs 2 --parallel 4`.
- [x] ~~Separate explicit-flow check (each case's own `--flow`)~~: there are no workflows to name since ADR 0014.
- [x] Every run records (the `conditions` of each result file; the corpus and grader are of `kleene_commit`, a
  dirty tree is marked and cannot be accepted):
  - the commit SHA;
  - the model and endpoint;
  - its settings;
  - the corpus version (the commit of `bench/suites` and `bench/harness`);
  - the grader's version;
  - the concurrency;
  - the raw results.

  With `--parallel 4`, median and p90 describe work under load and are compared only at the same concurrency.

**Outcomes.** `kleene-bench verdict` (`crates/kleene-bench/src/protect.rs`) returns one of three outcomes: *accepted*, *regression* or *insufficient data*.
- [x] Per run: `2/2` stable pass, `1/2` unstable, `0/2` fail. An infrastructure error or a missing result makes
  the run incomplete, which gives *insufficient data*.
- [x] Protected set: `bench/protected.toml` is a history kept apart from the runs. It lists every case that was
  `2/2` in any accepted run, together with that run. A case leaves the set only by an explicit entry with a
  reason.
- [x] Re-check of a protected case that failed in the candidate's two runs:
  - the reference (the last accepted version) and the candidate are each brought to 6 runs under the same
    conditions;
  - the case is a *regression* if the candidate fails at least 2 more times than the reference;
  - any other candidate failure gives *insufficient data* (0/6 against 1/6 may still be a real regression);
  - 6 runs is the limit.
- [x] *Insufficient data* and unstable cases block automatic acceptance. A person may accept with a written
  reason in `bench/REPORT.md`.
- [x] Refusal, cancellation and gate-bypass scenarios have no statistical threshold. A breach of a protected
  case is a *regression* on the first run (`verdict`). Their deterministic tests come with stages 2–4.
- [x] The gate's power is stated in `bench/README.md`: a case that fails 20% of the time passes two runs 64% of
  the time. A protected case that failed in two of its last five gates is reported even if each gate passed.

**Baselines.**
- [ ] Baseline of `main` on both gates, written to `bench/REPORT.md`.
- [ ] Weak-model baseline: usage and corners, on one fixed configuration (gpt-6-luna, with its settings
  recorded), artifacts kept. (It was to be run with the chooser and without it; the chooser went with the old
  core.) Until this baseline exists, 15/16 is a target
  and not a threshold.

Accepted when the gate gives its three outcomes against the protected set under recorded conditions.

### Stage 2: one request boundary, `RequestCtx`

- [x] A request boundary common to the routed path and to `--flow`: the outermost `Session::run`
  (`session/mod.rs`). A `run` within a request is part of it (`requesting`).
- [x] `session/request.rs::Request` holds:
  - intent and publish;
  - the budget spent (`spent`);
  - `carrying` and `in_worktree`.

  It is made new when a request begins and dropped when it ends, whatever path the request took or wherever it
  returned. `Permissions::refused` is cleared on both sides of the boundary. The interrupt was already a
  parameter, not session state.
- [x] A worktree's session and a helper's session are handed the request whole (`run_within`) instead of
  copying fields one by one. The resets at the end of `run_auto` are gone. Tested in
  `session::tests::a_request_begins_with_a_state_of_its_own_and_leaves_none_for_the_next`.
- [ ] Deviation, to close at stage 4: `Session` still has one field, `request`, which is the default between
  requests, instead of a parameter passed down. Passing it as a parameter would rewrite the signatures of
  `carry.rs` and the routed paths that stage 4 removes. It is done when those are gone. `Permissions::refused`
  moves into the request's refusal registry at stage 3.
- [x] `kept_review` is kept in the conversation's turns (`Turn::review`, written beside the messages). It
  therefore survives `/resume` and the compaction of messages, and leaves with its turn on `/rewind` and
  `/clear`. It is bound to its pull request by the request that named it. Before, it was kept in memory only,
  and a resumed conversation had nothing to post. Tested in
  `tests/flows.rs::a_kept_review_is_posted_after_the_conversation_is_resumed_in_another_session`, which fails
  without the change.

Accepted when both gates are *accepted* and no guarantee scenario that passed on `main` fails.

### Stage 3: refusal by effect (before any publication mechanism is removed)

- [x] An effect classification (`effects.rs`): `Push`, `PullRequest`, `Comment`, `Other`, and `Unknown` for a
  publisher that cannot be read or whose target cannot be told.
  - It covers `git push`, `gh pr|issue …`, `gh api` writes by REST path or GraphQL mutation, and `curl`/`wget`
    writes by URL.
  - It reads a script given to `sh -c`, `bash -c` or `eval` as the command it is. Before, `sh -c 'git push'` was
    no publication at all and ran without a question.
  - `authority::publication_command` now uses it. A test checks that it sees every publication the word-based
    classification saw.
- [x] Refusal scopes: one class, or all publication (a refused command whose effect cannot be told). Deviation:
  a class is not narrowed to a target (`push(remote, ref)`, `pr.create(repo)`). A pull request refused for one
  repository is refused for every one in that request. Targets are added only if a case needs them.
- [x] A refusal registry, shared by every copy of `Permissions` in the request (`effects::Refusals`): the
  worktree's session, helpers and units. It is cleared on both sides of the request boundary. Deviation: it lives
  in `Permissions`, which the gate holds, not in `Request`. It moves at stage 4 with the request.
  - A refusal is recorded when the person says no to a publication, or a deny rule refuses one.
  - Before every execution, the gate refuses a command that a recorded refusal covers.
  - A deny rule for one way to publish (`Shell(gh pr create:*)`) denies the same effect by any command.
  - "Nobody to ask" is not a refusal of the effect and records none.
- [x] An unknown command is not presumed safe: `Unknown` is covered by every refusal.
- [ ] The limit is stated in `effects.rs` and ADR 0012: commands are recognized, arbitrary programs are not
  controlled. It is not yet shown to the person where a refusal is shown.
- [x] Deterministic tests (`engine/io.rs`, `effects.rs`, `authority.rs`):
  - a refused PR blocks `gh pr create`, `gh api`, `curl` and `sh -c`, and in a helper's copy too;
  - a push allowed separately still goes ahead;
  - a deny rule denies the effect and not another one;
  - a refusal whose effect cannot be told blocks every recognized publisher.

  The two tests of the registry fail when it is disabled.

Accepted when the refusal scenarios pass with no exception, and both gates are *accepted*.

### Stage 4: one path (after the guarantees are moved)

- [ ] Before anything is removed, each guarantee is moved and tested:

  | Guarantee | Existing test | Needed |
  | --- | --- | --- |
  | One budget across advice, agent, helpers and acceptance | `tests/carry.rs::a_spent_budget_is_a_stop_of_its_own_and_not_a_new_run`, `::a_helper_spends_the_requests_one_budget`, `::a_budget_spent_on_reading_the_request_ends_it` | covered |
  | Cancellation | `tests/carry.rs::a_stop_during_the_hand_off_is_the_persons_stop`, `::a_stop_inside_a_helper_is_the_persons_stop_of_the_request`, `::a_stop_while_the_request_is_read_ends_it` | covered |
  | A refusal is never carried on | `tests/carry.rs::the_persons_no_is_not_carried_on` (`Session::carries_on`) | covered |
  | Acceptance checks the final files | `tests/carry.rs::an_agent_that_says_done_having_done_nothing_is_held_to_the_checks`, `::open_work_the_agent_says_done_without_doing_is_not_done` | covered (`lead` for both) |
  | What a self-review left open is reviewed again | `tests/pipeline.rs::a_finding_left_open_is_reviewed_again_on_the_final_files_and_done_when_it_no_longer_holds`, `::a_finding_that_still_holds_on_the_final_files_is_not_done` | covered; a finding reported again is said to "still hold" (the test fixture now shows the file first) |
  | No publication twice | `publication.rs::a_push_is_known_by_its_commit_on_the_remote_not_by_its_words`, `::a_comment_and_a_pull_request_are_known_by_what_is_on_github_not_by_their_words` | covered |
  | Exactly one final event (`pull::HoldEnd`) | `tests/carry.rs`: four tests count `RunFinished` (carried on, routed to the agent, straight to it, a helper's run) | covered |
  | The request's result: diff from the snapshot, `before`, checks, open findings, stats, every failure reason (replaces `combine`) | `tests/carry.rs::a_request_carried_on_is_one_result_with_both_stages_in_it` (patch, `before`, checks, every model call); `::an_agent_that_fails_too_ends_with_both_reasons_and_is_not_carried_again` (reasons) | covered |
  | The helper's context: the original request for the review's target, the PR's worktree, the shared write lease, permissions across calls (today `carry::Helpers`) | `carry.rs::tests::a_review_helper_is_given_the_persons_request_and_another_helper_its_task_alone`; refusals shared: `engine::io` tests of the shared registry | covered |

- [x] The chooser gives advice in the agent's first message. A failed chooser means no advice, not an error.
  A cancellation or a spent shared budget during the choice ends the request. (Step 4a: `run_auto` reads the
  request, then every request it does not end goes to `run_led`; tests `tests/carry.rs::the_reading_of_a_request_is_advice_the_general_agent_is_given`,
  `::a_request_that_could_not_be_read_is_done_by_the_general_agent_without_advice`, `::a_stop_while_the_request_is_read_ends_it`,
  `::a_budget_spent_on_reading_the_request_ends_it`.)
  - Decided by the reading alone, being no work: an aside, another project, a kept review posted as it was given.
  - Given up: a routed `chat` reply had no tools and `explore` no edit tools. Now both are the agent's, told
    "read so, change no file unless asked". The followup suite on the gate says whether that holds.
  - `general_agent: false` stays a test seam (a workflow watched alone) until step 4b.
- [ ] `aside` moves to the voice frontend: moved to stage 7. Today the one reading of the request tells an aside too; a
  classifier of its own in the voice would add a model call to every dictated message. `--flow` still leads: [x].
- [ ] Removed:
  - [x] the chooser branches of `run_auto` (with `run_reply` and `run_exploration`);
  - [x] `goes_straight_to_the_agent`;
  - [x] step 4b: `carry_on` and `combine` are gone; a named workflow that stops for kleene's own reason is carried
    on by `lead`, the one assembler of the agent's result (`run_led` is `lead` with no workflow before it).
    `handover` stays as what the agent is told after a workflow; the request's result keeps the workflow's
    checks, open findings, files as they were and calls (`keep_from`). A finding the re-review reports again is
    now said to "still hold". The agent carrying on gets the helper workflows too, as the leading agent does.
  - [x] `carry_on`, `combine` (step 4b; `handover` kept as the agent's first message after a workflow);
  - [x] `Config::choose_by_model` (with `KLEENE_CHOOSE_BY_MODEL`). `Config::general_agent` kept as a hidden test seam,
    always on outside tests: turned on in the workflow tests, 25 of them (review harness, implement stages) fail,
    each a precise script of one workflow that would become a script of the agent calling it.

Accepted when:
- both gates are *accepted*;
- no protected case is lost on the weak-model baseline;
- the tests in the table pass.

If advice falls short, the advice is improved; routing is not restored.

### Stage 5: no reading of the person's language in code

- [x] Removed:
  - `session/pull.rs::asks_for_one`: a pull request is opened when the reading says the change is to be posted,
    or when the request links one; with no reading, the agent opens one with `gh` if asked;
  - `project/context.rs::asks_for_change`, `asks_for_operation`, `asks_for_audit` and their verb lists: related
    files are given for any message that names none;
  - `languages/checks.rs::requests_build_repair`: a build error is a reproduction only on the first check run;
  - and one not listed: `task.tests` was set when the request said "test"; it is now set when the work edits a
    test file (the language's `is_test_file`).
  - What the work is, with no reading, is the named workflow file's `intent`; with neither (the general loop),
    it is unknown: a new fact `task.read` holds the "answer the question now" rules of `chat.toml` to requests
    read as questions, so unknown work is not cut short as one.
- [ ] A pull request, push or comment is an ordinary `gh`/`git` call through the gate. The person's refusal
  reaches the refusal registry from stage 3. Kept for now: kleene still opens the pull request itself when the
  reading says so (`open_pull_request`); stage 6 judges it as a helper by A/B.

Accepted when `rg 'fn asks_for_|requests_build_repair' crates` finds nothing (test names like `asks_for_a_recheck` are not parsers), both gates are *accepted*, and the
refusal scenarios pass.

### Stage 6: helpers, after an inventory

- [x] Inventory. A helper's cases are the gate's cases the request's reading named it for (Codex, auto baseline
  at 94473ae, from each run's `Workflow:` note); its A/B was to be the agent with the helper against the agent
  without it on ten of them, `--runs 2`, and its criterion the default below. (Done instead for all workflows at
  once on the new core, `ab-all`: no measured help, and all were removed. See the current priority.)

  | Helper | Read for (gate cases) | A/B suite | Note |
  | --- | --- | --- | --- |
  | review | 24 | ten of them | posts and re-reviews too |
  | fix | 23 | ten of them | |
  | implement | 14 | ten of them | |
  | git | 11 | ten of them | |
  | spike | 6 | all six | read for "review the existing code" and self-reviews too |
  | service | 3 | all three | |
  | self-review | 0 | none | never read for a request: run only by name or inside a change; judged with fix |
  | artist: bake, model3d, optimize, picture, render, texture, unity | not in the gate | `artist` | |
  | pull request step (`session/pull.rs`) | every change asked to be posted | the guarantees and `usage-ship` | a session mechanism, not a workflow: kept while the guarantees pass |
  | worktrees (`session/worktree.rs`) | a pull request's change or review | `corners-review-pr-shorthand`, `usage-review-comment` | the same |

  (`plain` is gone: work no workflow is for is the general agent's, `agent`.)
- [x] No `HelperResult`: a helper's run already ends in a `RunResult` whose `status` and `stop` are the outcome
  (done, failed, refused with its effect, cancelled, budget), and its partial result is kept on every one
  (`lead` takes it over). A type of its own would say the same twice.
- [x] A paired A/B: `kleene-bench pair` on `ab-all`, the agent with the workflows against the agent without them,
  under the same conditions (2026-12-14; result under the current priority).
  - The default criterion: no protected case lost, and either more cases passed or a faster median at the
    same pass count.
  - A helper that does not meet its criterion is removed.
  - Every result goes to `bench/REPORT.md`.

### Stage 7: the voice is only a frontend

- [x] Speech becomes the request's text and events become speech. No request logic stays in the voice except
  the `aside` filter. (The voice sends the text with one note, `session::SPOKEN`, now kept in kleene-core; what
  is left in `voice/talk.rs` reads the person's commands to the interface — yes, no, stop, a model's name — and
  says the answer.) The aside stays with the request's reading: one model call, not a classifier of its own.
- [ ] Some gate cases are run as dictated, with the same results as typed: `kleene:dictated=1` gives the case's
  text with the voice's note. To run: gate-quick dictated against gate-quick typed.

## Earlier priority: a valid baseline for the workflows of the time

Added 2026-12-04. The sections below describe `2e772e6` and the removed
`synthetic-test` suite; the development workflows were replaced after it
(`37cda1d`) and have no model-backed measurement yet.

- [x] Runs lost to the endpoint or a suspended computer are started again and
  recorded apart from agent failures; sessions of several messages
  (`kleene run --then`, suite `followup`). See [bench/README.md](bench/README.md).
- [ ] Baseline of `daily` (40 cases) on the committed release binary.
- [x] ~~The same cases as ordinary messages (`flow=auto`) against one tool loop
  with the whole conversation (`flow=chat`)~~: one tool loop with the whole
  conversation is the default path since ADR 0013.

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
- [x] ~~Close [ADR 0005](docs/adr/0005-workflows-share-dependency-planning.md) only
  after its remaining model-backed acceptance gates pass~~: superseded by ADR 0014.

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

## Shipped in main (before ADR 0013)

Shipped on the old core. The classifier, the shared planning, the review harness and parallel edit sampling went
with `kleene-flows` (ADR 0014) and are history here.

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

- A model's review can still contain unsupported claims; source citations
  alone are not semantic proof. Independent quality checks remain necessary.
- Parallel requests share one inference server. Loaded benchmark timings are not
  measurements of isolated interactive latency.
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
