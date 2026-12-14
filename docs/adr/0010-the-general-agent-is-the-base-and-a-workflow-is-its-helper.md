# 0010: The general agent is the base, and a workflow is its helper that cannot stop the work

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-13

## Context

A request went through rigid layers — the chooser, a task's intake, a workflow's contracts, its self-review —
and each could narrow it or stop it. In two weeks of real use every failure was such a layer: the chooser
failed on a field the model named its own way; the intake refused a change it could not scope from the
repository alone; "review the whole folder" became three entry files and said done; a self-review reviewed a
pull request's diff instead of the change made; a repair that could not reproduce a finding discarded checked
work; a headless run ended before the pull request was opened. Fixed one by one, the layers kept making new
ones. Claude Code and Codex hold up to any request because one loop — the model with general tools — does the
work, and nothing between can narrow or stop it.

## Decision

- **Open work the chooser routes is the general agent's from the start** (`session/carry.rs`, `run_led`): a
  change, a fix, an inquiry, a service or work no workflow is for goes to kleene's general loop with every tool
  and the gate, as Claude Code and Codex do it, under one budget and accepted on the same evidence as a hand-off
  (a change asked for is held to the project's check even when no file changed). A workflow the person names
  (`--flow`), and the workflows for defined jobs (a review, a self-review, an artist's operation, git), still
  lead, with the general agent behind them.
- **The agent's rules** (`prompts/chat.md`): the project's instructions are followed before the first change;
  "all of something" is listed from its source first; access it does not have is asked for, never searched for
  in files or profiles; a message the person adds while it works is answered at the next step, in their
  language. A message typed before the person stops a run is shown, not sent on its own as the next request.
- **A stop has a kind, set where it is decided** (`events::StopKind`): the person answered no (`Refused`), a
  rule or hook refused (`RuleDenied`), a question had nobody to ask (`NoOneToAsk`), the person stopped the run
  (`Cancelled`), a confirmed obstacle outside kleene (`External`: another project), the request's budget
  (`Budget`), else kleene's own failure (`Internal`). The gate (`engine/io.rs`) records the refusals of a
  request in `Permissions::refused`; `Session::classify` turns a run's end into its kind.
- **An `Internal` stop of any workflow is carried on, once, by the general agent** (`session/carry.rs`): kleene's
  own loop (`chat`, under the name `carry`, a fresh conversation), with every tool, the same model — Codex or
  Claude Code included, driving kleene's tools — and the same permission gate. Not the agent working on its own
  (`own.rs`), which would pass the gate by. A failed choice of workflow is carried on the same way. The other
  kinds are never carried on. What the general agent runs is not carried on again.
- **The two stages are one result.** A snapshot is taken before the workflow; the change is the difference from
  it; both histories (checks, findings, stats) are kept; the agent is told what the workflow changed and left
  open, and that what was published is not to be published again. The pull request step sees the whole change.
- **Done is taken on evidence.** After the general agent, acceptance runs the request's checks on the final
  files (whether or not the agent changed any), re-reviews what the self-review left open, and only then asks
  the model whether the request is met (a schema with `done` and `unfinished`). The model's word is a judgement
  of meaning; its error or a reply that is no verdict is not done.
- **A self-review left unrepaired is not done.** The task stops (`Internal`) with the change back as it first
  passed its checks and the findings kept; the repairs given up are saved in `.kleene/tasks/<run>.discarded.json`.
- **One budget per request**: choosing, the workflow, the hand-off and acceptance share `limits.model_calls`,
  with calls kept back for acceptance. Spent is `Budget`, a visible stop, not a new run.
- **A publication is known by what it does** (`publication.rs`): a push by its commit on that ref of that remote,
  a comment by its text on that pull request, a pull request by its branch. Before one is done — by the gate or
  the pull request step — the remote is asked; one already there is not done again, whatever command repeats
  it, and one whose answer was lost is found done. A push of new commits is another publication.
- **A review of named code says its coverage** against the files the request names, fixed before any is left
  out: a folder the request writes out is listed by rule (the project's source files there, not generated), not
  by the model; a file too big to read is left out and said, not the end of the review.
- **The run's end is said once**, after the hand-off, acceptance and the pull request (`pull::HoldEnd`, which
  holds only the outermost end).

## Consequences

A request a workflow cannot finish costs more calls (the hand-off and acceptance) instead of failing. The
workflows stay: they still do what they do well, and their tests (`tests/flows.rs`, `tests/pipeline.rs`) watch
them alone with `Config::general_agent` off. `tests/carry.rs` holds the rules: the hand-off once, the person's
no not carried on, a stop during the hand-off, a spent budget, a judgement that is no verdict, an agent that
says done having done nothing, an agent that fails too. The intake's own hand-off to an agent working on its
own (ADR 0008's addendum) is replaced by this one. Measured on the bench suites `usage`, `corners` and
`art_corners` against the version before and against Codex alone.

## Later: workflows as the agent's tool, done on facts alone

Every routed request but git's and a named `--flow` is the general agent's. The workflows made for defined jobs
(review, self-review, the artist's operations) are its `workflow` tool: each runs in a session of its own that
shares the model within the request's budget, the index, the memory, the write lease and the permissions, and
gives back its account (status, answer, files, findings) with a word to finish what it left. The model's
judgement of whether the request is met was removed from acceptance: it refused work that was done. On the usage
suite with Claude Haiku this took kleene from 9/16 to 15/16 (Claude Code alone: 14/16).
