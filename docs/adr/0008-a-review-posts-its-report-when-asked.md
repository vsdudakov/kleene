# 0008: A review posts its report when the request asks, and reads the reviewed repository's instructions

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-13

## Context

A request is given to exactly one workflow ([0002](0002-the-model-selects-the-workflow.md)). "Review this
pull request and post a comment with the results" was given to `review`, whose every state only reads: the
review ran, the comment was never posted, and the run ended `done`. Half of the request was dropped and
nothing said so.

The same review was of another repository's pull request, by its link. The system prompt carried the
instruction files of the folder kleene was started in, and none of the pull request's own repository; nor
were instruction files that lie beside changed files, below the root, read in a checkout.

## Decision

- The chooser's `choose_flow` answer has `publish`: whether the request also asks for the result to be
  posted where others read it. It is the model's reading of the request in its own language, never a word
  matched in it. The workflow's intent is unchanged: a review that is posted is still a `read`.
- `review` has one state that writes outside this computer, `publish` (`harness:publish_review`), entered
  after `review.reported` when `task.publish` holds. The engine, not the model, composes the command from
  the link in the request: `gh pr comment <number> --repo <owner/repo> --body-file <report>`. The body is
  the validated report ([0004](0004-review-drafts-are-not-final-reports.md)), never a draft.
- The command passes the same gate a model's shell command would. It is a publication, and a publication
  is the person's to allow in every mode, as in Claude Code: unless a rule allows it
  (`Shell(gh pr comment:*)`), the terminal asks, automatic mode included; "don't ask again for any …" saves such a rule. A run
  with nobody to ask (`kleene run`, the bench) refuses it (`agents::NOBODY_TO_PUBLISH`).
- A request to post a review already given ("post it") posts the report kept from the last review of a
  pull request named by its link, and reviews nothing again.
- A review that was to be posted and was not (no link in the request, a refusal, `gh` failing) ends
  `stuck` with the reason. The report remains the run's answer.
- Instruction files are `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `GEMINI.md`, `.cursorrules` and
  `.github/copilot-instructions.md` (`instructions::NAMES`). Before a review, those that lie in a changed
  file's directory or above it and are not already in the system prompt are put before the review; a
  per-file review gets those that speak for its file. For a pull request reviewed by its link they are read
  from its own repository at the base commit (`gh api`), so a change cannot write the rules it is reviewed
  by, and when that repository is not the checkout here the review is told that the system prompt's
  instructions are another repository's.

Code: `engine/harness/review_pull.rs`, `instructions.rs`, `session/routing.rs`,
`flows/developer/review.toml`. Tests: `tests/flows.rs`, `session/routing_tests.rs`.

## Consequences

- Automatic mode no longer refuses a post or a push outright: it asks, as it already did for nothing
  else. `kleene run` in automatic mode still never posts without a rule.
- An explicit `/review <link>` does not go through the chooser and posts nothing.
- A request to post a review of local changes stops as stuck: the pull request of a branch is not looked up.
- Instruction files that could not be fetched are a warning; the review goes on without them.
- Rejected: a chain of workflows chosen for one request (`review`, then `service`). It changes routing,
  history and status for every workflow to serve one sequence.
- Not measured with a real model: whether choosers set `publish` reliably. The scripted tests establish
  the execution path only. The `gh` calls were tried by hand against a real pull request (reads only).

## Addendum 2026-12-13: a folder's instructions, and imports

As Claude Code does, an instruction file in a folder below the root reaches the model the first time a tool
opens a file there (`read`, `edit`, `write`, any built-in tool with a `path`): its text follows that tool's
result, once a run (`Run::instructions_given`), and the terminal notes it. An instruction file's `@path`
imports (relative to the file, absolute, or from `~/`) are read after its own text, each file once, to
depth 5 (`instructions::with_imports`); an `@` in code, inside a word or naming no file is not one. Imports
are followed in local files only: those of a pull request's repository fetched by `gh` are taken as they are.
Tests: `instructions.rs`, `tests/flows.rs`.

## Addendum: a change asked for in a pull request

The chooser's `publish` also marks a change asked to be opened as a pull request ("fix them in one PR"). When
the change is done, the session commits the changed files (on a new `kleene/…` branch when it is on the default
one, else on the person's branch), pushes and runs `gh pr create`, or answers with the pull request the branch
already has. The push and `gh pr create` go through the same rule: an allow rule that names them, else the
person's yes, and never from a run with nobody to ask. A change that was to be opened and was not ends stuck,
saying why; the change itself stays in the tree.
