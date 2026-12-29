# 0005: Skills, agents and flows are the person's or the project's own files, on the one agent core

Status: accepted
Date: 2026-12-14

## Context

kleene has no built-in workflows ([ADR 0003](0003-no-workflows-the-agent-alone.md)). The person still wants three
things Claude Code has, or that they build on it:
- skills: instructions for one kind of work;
- agents of their own: instructions, tools and a model for one role;
- flows: state machines that hand the steps of one piece of work to such agents, each with its skills.

These are written by the person or the project for their own work. kleene does not ship them, and does not choose
between them for the agent.

## Decision

Each is a file the person or the project writes, read from the places Claude Code reads (and kleene's own), and
given to the one agent of ADR 0003 as a tool. None is a second engine.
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

What stays true: with no such file there is no such tool and nothing in the prompt, and kleene is as ADR 0003 left
it.

## Consequences

- A skill or an agent written for Claude Code works in kleene as written. Claude's own model names keep the
  session's model.
- Each was checked on the local model (inkling-2-mini): a project's skill read and followed; a project's agent
  started for the work it is for, and for `@bug-hunter`, waiting for its report; a flow of three states with two agents and a skill ran to `approved`.
- A flow's worth is that of the person's own design. kleene ships none, so none is measured on the bench.
- Another step's report is quoted in a task as that agent's: put bare, a finder's "I only report, I don't fix" kept the fixer from fixing.

## A flow waits for a word from outside

A program that keeps a team's work can write its process as kleene's flows. Such work waits for days on things
outside a run: a person's yes, a pull request merged, a ticket closed.

- **A state with no task waits** for a word. The run is kept in `<sessions>/flows/<session>/<run>.json` and the
  flow returns. `/flow resume <run> <word> [what to add]` continues it in the same session, which can be reopened
  interactively or with `kleene run --resume <session>`. What is added is the waiting state's report. Going on takes
  the file by renaming it, so of two at once one goes on.
- `on` at a flow's top holds words every waiting state takes (`closed = "done"`); a waiting state's word may lead
  `back`. The 20 steps count over all of a run's legs.
- The layout of the sessions folder is known to [`sessions.rs`](../../crates/kleene-core/src/sessions.rs) alone,
  and the files of the runs to [`flows/runs.rs`](../../crates/kleene-core/src/flows/runs.rs). A frontend reads
  neither: a conversation that goes on tells it the runs that wait (`flows_waiting`).
- A flow tells its frontend each state (`flow_started`, `flow_step`, `flow_waits`, `flow_ended`), and runs the
  person's hooks there: `step_start`'s output is added to the step's task (what the program knows now of the
  ticket), and its failure refuses the step.
- kleene stays a program that runs and ends: what wakes a waiting run (a timer, a webhook) is the caller's.

## A state may be a command, with no model

Much of such a process is decided by facts no model should be asked for: the checks are green, the pull request
conflicts, the ticket was moved. And a step on the way is often something to do, not to think about: move the
ticket, post the draft.

- **A state with `run`** is the person's own command in place of an agent, run as a hook is, with the flow's
  place in its environment (`KLEENE_FROM` and the report before it among them). What it prints is the state's
  report; the state after it is `next`, or the one its last `NEXT: <word>` line names. It is no second engine: the
  conditions are the program's, and the flow holds only the words and where they lead, as for an agent's report.
- **A command that fails or names no word the state has leaves the run waiting there.** `again` runs it once more;
  a word told from outside goes on as from any waiting state. So "nothing to do yet" needs no state of its own.
- **`most` and `past` bound one state** between the words told to a run from outside: the time after its `most`,
  the run goes to `past` (a person's question, as a rule), and the person's word counts each state anew, so what
  they sent back works again. A command's `again` is no such word.
- **`tries` and `failed` on an agent's state** say what a step that did not finish does: the run waits there for
  `again`, and after `tries` times in a row goes to `failed`. A failure is not a turn of the flow's own logic, so
  it has its own count, apart from `most`; a person's stop is no try.
- **A command asked once more is told so** (`KLEENE_WORD=again`): a program that keeps what it saw when the run
  came to its state can tell that from being asked again.
- **A command state may lead `back`**, where the run came from, by a word told to it while it waits or by the
  `NEXT: back` it prints: a state that both reads the facts and waits for a person needs no second state. `most_steps` at a flow's top is the number of its agents' steps, 20
  where it names none: work that lives for days takes more than a flow written for one sitting.
- A command asks no model and is no agent's step; a leg that goes through 200 states without waiting or ending is
  stopped, so a loop of commands ends.
