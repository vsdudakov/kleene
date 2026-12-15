# 0018: The permission modes are Claude Code's, and auto goes by rules

Status: accepted
Date: 2026-12-15

## Context

kleene had the modes ask, accept edits, auto and plan under names of its own. A person who comes from Claude Code
expects its names and what they do. In kleene accept-edits asked about `mkdir`, a plan was only words (the person
changed the mode and asked again), and auto ran `git reset --hard` unasked.

## Decision

- The names are `manual`, `acceptEdits`, `plan`, `auto`, in that order on Shift+Tab; `--permission-mode` takes them.
  `ask`, `--ask` and `--auto` stay. An MCP server is still told `ask`. A wrong name is an error, not the default.
- kleene still starts in auto mode, as the person decided earlier; Claude Code starts in manual.
- Accept-edits also runs plain file commands whose every path is inside the project
  ([`gate/editing.rs`](../../crates/kleene-core/src/gate/editing.rs)). What cannot be proved so asks.
- In a turn that begins in plan mode the agent is offered `present_plan`
  ([`tools/plan.rs`](../../crates/kleene-core/src/tools/plan.rs)). The gate shows the plan and asks; a yes changes
  the mode, and the same turn carries the plan out.
- Auto asks before what cannot be undone
  ([`gate/danger.rs`](../../crates/kleene-core/src/gate/danger.rs)). Claude Code has another model judge each
  command; kleene goes by a list of the kinds that judge blocks by default.

## Consequences

- A judge would add one model call to each command: about two seconds with Claude, four with Codex. The list costs
  nothing, and sees only what is on it. The sandbox stays the boundary for a program that does harm on its own.
- Claude Code refuses a blocked command and tells the model why; kleene asks the person, and refuses when nobody is
  there.
- Checked by tests of the gate and the agent, and in a terminal: the four modes, and a plan shown, approved and
  carried out.
