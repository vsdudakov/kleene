# 0016: Skills, agents and flows are the person's or the project's own files, on the one agent core

Status: accepted
Date: 2026-12-14

## Context

ADR 0014 removed kleene's built-in workflows: on the bench they gave no measured help, and they cost a second
core. The person still wants three things Claude Code has, or that they build on it:
- skills: instructions for one kind of work;
- agents of their own: instructions, tools and a model for one role;
- flows: state machines that hand the steps of one piece of work to such agents, each with its skills.

These are written by the person or the project for their own work. kleene does not ship them, and does not choose
between them for the agent.

## Decision

Each is a file the person or the project writes, read from the places Claude Code reads (and kleene's own), and
given to the one agent of ADR 0014 as a tool. None is a second engine.
- A skill is `<name>/SKILL.md` ([`skills.rs`](../../crates/kleene-core/src/skills.rs)). Its description goes in the
  prompt; the `skill` tool reads the whole of it; the person types `/<name>`.
- An agent of one's own is `<name>.md` ([`subagents.rs`](../../crates/kleene-core/src/subagents.rs)). As in Claude
  Code, the main agent starts it with `start_agent`'s `agent` when the work is one it is for, writing its task from
  the conversation, and always when the person names it (`@reviewer …`). A flow's step uses one too. It is a background agent as any other, with its instructions after kleene's own, its tools
  only, its model and effort, and its skills' instructions.
- A flow is `<name>.toml` in `.kleene/flows` or `~/.config/kleene/flows`
  ([`flows.rs`](../../crates/kleene-core/src/flows.rs)). Each state names an agent and a task. A transition is
  `next`, or the word the agent ends its report with (`on`). Only the person runs one (`/flow <name> <input>`):
  the model is not offered flows, as the person decided. Each step is a background agent of
  [`agents.rs`](../../crates/kleene-core/src/agents.rs), one after another, at most 20 steps. Another step's report
  is put in a task marked as that agent's, and the conversation keeps what the flow did.

What stays true: with no such file there is no such tool and nothing in the prompt, and kleene is as ADR 0014 left
it.

## Consequences

- A skill or an agent written for Claude Code works in kleene as written. Claude's own model names keep the
  session's model.
- Each was checked on the local model (inkling-2-mini): a project's skill read and followed; a project's agent
  started for the work it is for, and for `@bug-hunter`, waiting for its report; a flow of three states with two agents and a skill ran to `approved`.
- A flow's worth is that of the person's own design. kleene ships none, so none is measured on the bench.
- First run: a finder's report put bare in the fixer's task ("I only report, I don't fix") kept the fixer from
  fixing for three rounds. Reports are now quoted as another agent's.

## Addendum (2026-12-18): a flow waits for a word from outside

A program that keeps a team's work (Underdy) is to keep only its screens and connections, with its process written
as kleene's flows. Its work waits for days on things outside a run: a person's yes, a pull request merged, a ticket
closed. A flow was one run to its end, held by nothing.

- **A state with no task waits** for a word. The run is kept in `<sessions>/flows/<run>.json` and the flow returns;
  `/flow resume <run> <word> [what to add]` goes on with it, in any kleene of the project, the person's or a
  program's (`kleene run`). What is added is the waiting state's report. Going on takes the file by renaming it, so
  of two at once one goes on.
- `on` at a flow's top holds words every waiting state takes (`closed = "done"`); a waiting state's word may lead
  `back`. The 20 steps count over all of a run's legs.
- A flow tells its frontend each state (`flow_started`, `flow_step`, `flow_waits`, `flow_ended`), and runs the
  person's hooks there: `step_start`'s output is added to the step's task (what the program knows now of the
  ticket), and its failure refuses the step.
- kleene stays a program that runs and ends: what wakes a waiting run (a timer, a webhook) is the caller's.
