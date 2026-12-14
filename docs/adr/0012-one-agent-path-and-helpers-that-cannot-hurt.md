# 0012: One agent path for every request, and helpers whose absence costs nothing

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-13

## Context

ADR 0010 found that every failure in real use was a layer that could narrow or stop a request, and that fixing
the layers one by one kept making new ones. The general agent was added behind the workflows, but the layers
stayed. On `main` at `40e5849` one request can take any of roughly ten paths:
- straight to the agent;
- the chooser, then `aside`, a kept review being posted, `chat`, `explore` or one of 19 flows;
- an `Internal` stop of the flow, then `carry_on`, then acceptance, then the pull request step.

Each of those paths runs on every model backend and on every frontend. A fix is checked on the path where a
request failed and changes behaviour on the others unseen.

Three things make this worse:
- **Two sources of intent.** The chooser returns `intent` and `publish`, while keyword readers decide the same
  questions again:
  - `session/pull.rs::asks_for_one`, which handles Russian and English negation itself;
  - `project/context.rs::asks_for_{change,operation,audit}`, with their verb lists;
  - `languages/checks.rs::requests_build_repair`.
- **Per-request state on `Session`.**
  - `routed_intent`, `routed_publish` and `spent` are set before a run and reset after it in `run_auto`.
  - `carrying`, `in_worktree` and `Permissions::refused` also live for one request only.
  - The explicit `--flow` entry (`Session::run`) reads the same fields.
- **The bench covers the routed path only in part.** `usage` (16), `corners` (39) and `followup` (4) run as
  `kind = "auto"`. `regression`, `smoke` and most of `daily` pin their kind's flow (`runners/kleene.rs`:
  `task.kind.flow()`) unless `flow=auto` is given.

Over 30 days the history shows 247 commits averaging +447/−31 lines.

The chooser is kept on by default because weak models needed it. The two records disagree:
- `config.rs` (`choose_by_model`) cites usage, gpt-6-luna: 15/16 with the chooser, 11/16 without; there is no
  measurement artifact for this in `bench/REPORT.md`;
- ADR 0010 records usage with Claude Haiku: 9/16 → 15/16.

## Decision

### Rule

Turning a helper off never takes away the tools the agent needs to do the request. That the helper's absence
makes nothing worse is shown on the corpus, within the gate's stated power. No claim is made that an arbitrary
request will succeed.

### What this replaces in ADR 0010

These provisions are replaced:
- "Open work the chooser routes is the general agent's from the start": every request is the agent's. The
  chooser only advises.
- "An `Internal` stop of any workflow is carried on, once, by the general agent" and "A failed choice of workflow
  is carried on the same way": a helper's failure is a tool result the agent reads. There is no hand-off.
- "The two stages are one result": the parent assembles one result from the helpers' typed results instead of
  `combine`.

Kept unchanged:
- the agent's rules;
- the stop kinds;
- done taken on evidence;
- a self-review left unrepaired is not done;
- one budget per request;
- a publication known by what it does;
- a review of named code says its coverage;
- the run's end said once.

### One request boundary

Every request, routed or `--flow`, enters through one boundary in `Session`. There a `RequestCtx` is created
that holds:
- intent and publish as advice;
- the budget and its spending;
- the interrupt;
- the request's refusal registry;
- `carrying` and `in_worktree`.

It is passed to the agent loop and to every helper, and is dropped with the request. No field of `Session`
lives for one request only.

`kept_review` lives between requests. It is bound to its pull request (owner, repo and number, or the change it
reviewed) and survives `/resume` and history compaction. The in-memory field does not survive a resume today.

### One path

A routed request goes to the agent loop (`run_led`).
- The chooser's answer becomes advice in the agent's first message: a fitting helper, another project named.
- A failed chooser means no advice. It is never an error. A cancellation by the person or a spent shared
  budget during the choice still ends the request.
- A named `--flow` still leads, as a person's explicit choice.
- `aside` is the voice frontend's filter.
- `chat`, `plain`, `aside`, `reply` and `explore` are not helpers.

### The request's result

A helper returns a typed result. The parent assembles the request's single result from it:
- the diff from the snapshot taken before the request;
- the original contents of the changed files (`before`);
- the checks, and the findings still open;
- the summed stats;
- every failure reason.

The parent also gives each helper what `carry::Helpers` gives today:
- the person's original request, for a review to find the pull request it names;
- the worktree of that pull request;
- the shared write lease;
- the permissions, kept across calls.

### Helper contract

A helper returns `HelperResult { outcome, result }`. The `result` (the typed result above) is kept whatever
the outcome, including `Refused`, `Cancelled` and `Budget`: before it stopped, the helper may have changed files.
The `outcome` is exactly one of:

| Outcome | What follows |
| --- | --- |
| `Done` | The agent goes on with it. |
| `Failed(reason)` (the helper's own error) | The agent goes on by other means. |
| `Refused(effect, scope)` (the person or a rule) | The effect is recorded in the request's refusal registry. |
| `Cancelled` | The request ends. |
| `Budget` | The request ends with the best result so far, saying what is unverified. |

A helper does not read the person's language, keeps no session state and publishes nothing past the gate.

### Refusal by effect

Today `Permissions::refused` holds only a stop kind, and `publication.rs` only checks whether a publication was
already done (`None` covers both an unknown command and an unreachable remote). It is not a prohibition. A new
mechanism is needed:
- **An effect identifier:**
  - `push(remote, ref)`;
  - `pr.create(repo, branch)`;
  - `comment(repo, pr)`;
  - and so on for other effects.
- **A scope:** that single effect, one class of effect (all pushes to that remote), or all publication.
  Refusing a pull request does not by itself refuse a push that was separately allowed. Refusing all
  publication is its own scope.
- **A registry** in `RequestCtx`, shared with helpers.
- **A check before every execution**, by the gate.

The guarantee covers the commands that `authority.rs` recognizes. Its classification covers recognized
commands, not arbitrary programs, and parsing shell commands cannot extend it. Enforcing a refusal against an
arbitrary script needs control of execution and network capabilities. That is not claimed here, and it is
stated where refusals are shown.

## Consequences

- **Removed:**
  - the chooser's branches in `run_auto`;
  - `goes_straight_to_the_agent`;
  - `carry_on`, `combine` and `handover`;
  - the flags `general_agent` and `choose_by_model`;
  - the keyword readers named above.

  Each removal happens only after what it guaranteed has been moved and tested.
- **The gate has three outcomes: accepted, regression, insufficient data.** It decides with limited statistical
  power. A case that fails 20% of the time passes two runs 64% of the time. The gate's reports say so. For
  refusal, cancellation and gate bypass, any reproduced defect blocks the change, and deterministic tests carry
  those guarantees.
- **The weak-model result is a target until it is reproduced.** After a fixed-configuration baseline with
  artifacts, the condition is that no protected case is lost on that model. A total such as 15/16 is not enough
  on its own, because it can hide one case lost for another.
- **Rejected:** keeping the chooser as a router while fixing its misroutes. That is the loop ADR 0010 already
  described.
- This record becomes `accepted` when the stages in `TASKS.md` pass their acceptance. Until then ADR 0010 is in
  force unchanged. Order, commands, thresholds and the helper inventory live in `TASKS.md`. Measurements live in
  `bench/REPORT.md`.
