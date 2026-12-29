---
title: Working with kleene
description: One agent, its commands, agents in the background, going back to before a turn, memory, and commands of your own.
---

# Working with kleene

kleene is one agent: say what you want, and it reads, runs, edits and checks with its tools until the work is
done, then answers with what changed and how it was checked. There is nothing to choose first: a review, a fix,
a feature, a question, a Git operation or an artist's work are all requests to the same agent.

## Commands

| Command | What it does |
| --- | --- |
| `/fix [task]` | Run the project's check and fix what fails (or fix what is named) |
| `/review [description \| PR \| --base ref]` | Review the changes, a pull request or named code |
| `/bg <task>` | Start an agent in the background (or just ask: "run an agent to …") |
| `/agent <id>` | Open an agent's output and draft, including after it finishes. Use 0 for main. |
| `/retry` | Edit the last task in this chat. Enter sends it. |
| `/agents` | List the agents |
| `/flow [name input]` | List your [flows](#flows-of-your-own), or run one |
| `/clear` | Start a new conversation |
| `/resume [id]` | List kept conversations, or continue one; from the shell, `kleene --resume [id]` |
| `/exit`, `/quit` | Leave; kleene says the command that continues this conversation |
| `/rewind [n] [code\|chat]` | Go back to before turn `n`: its files, its conversation, or both |
| `/plan [task]` | Plan mode: look, change nothing, present a plan to approve |
| `/effort <level>` | How hard the model thinks, for the agent and every agent it starts |
| `/model [name]` | Show the models, or switch |
| `/voice [on\|off]`, Ctrl+F | Toggle voice or turn it on or off explicitly |
| `/settings layout [on\|off]` | Fix words typed in the wrong keyboard layout as you type (Ctrl+T: the word before the cursor) |
| `/settings permissions`, `/settings memory` | Show the saved allow and deny rules; show the memory |
| `/remember [--me] <text>` | Keep a line for this project (`--me`: for you, everywhere) |
| `/update` | Update kleene, the way it was installed |
| `/help`, `/exit` | Commands and shortcuts; leave |

`/fix` and `/review` are requests in so many words; "review the changes" means what is not committed, else what
the branch has over the branch it came from, and with none the answer is that there is nothing to review.

## Permission modes

The modes are Claude Code's, by its names. Shift+Tab goes from one to the next; the line under the input says
which is on. `--permission-mode <mode>`, `"mode"` in the settings or `KLEENE_MODE` sets the one to start in: `auto`
unless you say.

| Mode | Goes ahead without asking |
| --- | --- |
| `manual` | What only reads |
| `acceptEdits` | Changes of files: the file tools, and `mkdir`, `touch`, `rm`, `rmdir`, `mv`, `cp`, `sed -i` on plain paths inside the project |
| `plan` | What only reads. The agent looks, then shows a plan: "Yes, and use auto mode" and "Yes, manually approve edits" carry it out at once, "No, keep planning" waits for what you say |
| `auto` | Everything but what is named below |

In every mode a push, a pull request or a post asks unless a rule of yours allows it, and your deny rules hold.
Auto mode also asks before what cannot be undone or reaches past the project:

- uncommitted work thrown away: `git reset --hard`, `git checkout .`, `git restore .`, `git clean -f`,
  `git stash drop`; `git remote add` and `set-url`;
- `rm -r` of the project itself, of `.git`, or outside the project and the temporary folders;
- a program run straight from the network (`curl … | sh`);
- `terraform apply` and `destroy`, changes to a Kubernetes cluster, `npm publish` and the like, a deploy to
  production, a dropped database, a disk erased.

Claude Code has a second model judge each command in auto mode. kleene goes by this list instead: it costs no time
and no tokens, and a danger not on it is not seen. An allow rule (`Shell(git clean:*)`) lets one of these go ahead.
With nobody to ask (`kleene run`), it is not run, and the agent says so.

## A folder you trust

The first time kleene starts in a folder it asks whether you trust it: it will read the files, and use what the
project sets up (`.kleene/settings.json`: its allow rules, hooks and MCP servers; and its commands). A yes is kept
in `~/.config/kleene/trusted.json` for the Git repository's root (or the folder, outside one), and covers the
folders inside it; in your home folder it holds for that run only. A no exits. `kleene run` does not ask: it says
on stderr that the folder is not one you trusted, and goes on as it was told to.

Outside a Git repository kleene says so at the start: `/rewind` puts back what a turn changed for as long as the
session goes on, but after it there is no history to go back to.

## Keys

- **Esc** stops the turn at work, or the `!` command. A message you typed meanwhile that the agent had not read is
  back in the input, not sent. **Esc Esc** on an empty line lists the turns to go back to.
- **Ctrl+C** interrupts what works. With nothing at work it clears the text (↑ brings it back), then exits.
- **Ctrl+B** sends the running command, the MCP call (a bake, a render), or the agent waited for, to the background,
  and the turn goes on without it (↓ to see it). It does so for the agent in view, a background agent too. A command
  there has no time limit and ends with kleene, or with the agent that sent it; an MCP call keeps its server's time
  limit. A call that runs long says so on its line. In tmux press it twice.
- **Enter** during generation interrupts that reply so the agent can take your clarification in the same turn.
  A command or MCP call that can continue in the background moves there. Pending messages appear above the input.
  Each agent has a separate draft. **Esc** in an agent's view returns to main. **Ctrl+C** stops the agent.
- `/clear` and `/resume` stop the background agents and commands of the conversation before: their reports would
  come into one that knows nothing of them.
  Both interrupt the active turn and discard buffered `!` output. Messages sent during the switch wait until the new
  chat is ready. If the requested session cannot be opened, those messages return to the input.
- **Ctrl+X Ctrl+S** or **Ctrl+Enter** sends a waiting message now: the command or the agent waited for moves to the
  background; a reply being written, or other work, is stopped.
- **↑** on an empty input takes a waiting message back, to change it and send it again. One the model has read stays.
- **Ctrl+O** opens the output of the running command, and closes it: closed, its last line is shown under it. A click
  on the command does the same, and a click on an agent's row under the input shows that agent.
- A result, a diff or the reasoning shown in short ends with **▸**: a click on it opens it in full, and closes it
  again; **Ctrl+O** does that to the last one.
- The task list is one row above the input, how far the work is and the step at hand: a click or **Ctrl+Q** (Alt+T too) shows
  every step.

A click reaches kleene once the input is at the bottom of the screen. While there is something to click, a turn of the
wheel or a drag beside it gives the mouse back to the terminal, to scroll and select.

## Agents in the background

The agent can start agents of its own for parts of the work that do not depend on each other (four run at
once), each on the model and effort you chose, each with its own connections to the MCP servers. A question one
of them asks you is shown as that agent's.

For a text question from agent 3, type `#3 your answer` in main. Open the agent to review a permission request.
Press **↓** with an empty input or **Alt+↓** with a draft to open the first agent waiting for you.
If nobody is waiting and one task is running, this opens that task: **Esc** returns to main and **Ctrl+C** stops
the task. Otherwise it opens the task list, including finished tasks. Use `/agents` to open the list directly.
The digits 0–9 select the displayed agent ID.
When a task you started with `/bg` finishes, open it with `/agent 3` (using its ID) or choose it from the list.
Press **R** to run it again or **E** to edit the request first. **Enter** submits the edit and **Esc** cancels it.
Your chat draft stays in place. The list shows one row per task. Use **←** and **→** in a finished task to read
earlier and later attempts. You can retry from the latest attempt.

The notification costs no extra model call. The main agent can process several ready reports from its own agents
in one turn. Stopping the main turn dismisses pending automatic reports.

The agent manages those at work: it lists them, tells one more while it works, and stops one or all, so you can
just ask ("stop all the agents"). Stopping its turn does not stop them.

With `--sandbox` the commands the model runs write only in the project, temp and caches, and reach no network unless
you allow it: on macOS, and on Linux with `bwrap` (the package bubblewrap). Where it cannot work, kleene says at the
start that nothing is isolated.

### A closed sandbox

They still read the whole disk. A server that runs kleene for other people closes it with `"sandbox": {"read": [...]}`
in the settings (`KLEENE_SETTINGS`): the commands then read the system's programs, libraries and `/etc`, the project,
the places they write (`write`) and the folders named in `read`, and nothing else, not your home; of the temp folder
only kleene's own. On Linux they also run in namespaces of their own, so they see no process but theirs, nor another's
environment in `/proc`. Name the home the commands work in among `write` (Git stops at a `~/.gitconfig` it may not
read), and the toolchains outside the system's folders among `read`. kleene's own reading, editing and search keep to
the project either way. The sandbox is taken from your settings, never a project's: a repository cannot open it. On
Windows reading is not closed.

On Windows it holds the making and changing of files alone, with [busybox](https://frippery.org/busybox/) on the path: commands run through
its `sh`, as Git's does not start with the rights left to them. `scoop install busybox` installs it; its author's
`busybox64u.exe`, taken first when it is there, also reads letters outside the system's own language.

- **Deleting is not held**: a command can delete and rename your files anywhere, and change their permissions.
- **The network is not cut**: commands reach it without `--web` too. kleene says both at the start.
- Of the temp folder, only kleene's own is written to. A folder open to every user stays open, and so does a disk that
  keeps no permissions (FAT, exFAT).
- The project and the caches each keep one entry in their permissions, for an identity no account has
  (`S-1-5-21-…`): it lets nobody in. Setting it goes through every file there, so the first command in a large
  project waits for it.
- What Git itself runs through its own `sh` (hooks, some helpers) does not start there.

## Worktrees

A Git worktree the agent makes for a piece of work goes in the project's `.kleene/worktrees/<name>`, named for
the work, on a new branch `worktree-<name>` (as Claude Code's `.claude/worktrees/`). Its files are changed with the
agent's own tools, as the project's are.

At the root of a Git repository with a commit, sequential flow agents share one checkout per run.
It starts from HEAD with a copy of tracked changes, including staged changes. Untracked and ignored files
are excluded. Subsequent command steps run in that checkout too. Hooks still run in the project directory.
The checkout survives pauses. Keep its branch in place until the run ends. Inspect the reported checkout
before bringing changes back to your project. Kleene leaves merging to you.
Parallel agents have separate worktrees based on the project HEAD. They exchange reports, not working files.

## Going back

Before a turn changes a file, the file is kept as it was. `/rewind 3` puts back the files and the conversation
of turns 3 on; `/rewind 3 code` only the files, `/rewind 3 chat` only the conversation. A change that failed is
not undone.

What the agent's shell commands changed, made, removed or renamed in the project is put back too, with its
permissions. What to know of it:

- **Only files are put back, not Git's history.** A commit, a branch or a checkout stays as the command left it, and
  so does the index: after a rewind, `git status` shows the files as changed against it.
- **Not looked at**: what Git ignores, submodules, other repositories and worktrees inside the project, and anything
  outside the project's folder. Outside a Git repository: hidden folders, `node_modules`, `target` and `__pycache__`
  (a `.gitignore` is not read there). Empty folders are not brought back.
- **Not kept, and named when you rewind** ("Not put back: …"): a file larger than 10 MB that Git does not have as it
  was, or whose filters (`.gitattributes`, line ends) the command changed; what is past 256 MB to copy before one command or 1 GB in a session; and every command's changes in a folder of
  more than 200,000 files (50,000 outside Git) or in your home folder. A file that a command moved into the project
  is left where it is, as it may be the only copy; so is one it unpacked or copied with an older time.
- **A file changed after the turn did**, by you or by something else, is not lost without a word: kleene names it and
  puts nothing back. The same `/rewind` again puts it back too, over that change.
- A file you, or an agent in the background, changed while a command of the turn was running is put back with no
  question: kleene cannot tell whose change it was.
- A command still running is rewound as far as it got; what it changes later is not, and kleene says so.

The files of a background agent's work are not rewound. The copies last as long as the session: a conversation taken
up again with `/resume` has no turns to go back to.

## Memory

The agent keeps by itself what took it effort to find out, or you told it, and will matter again: how the tests must
be run, why something is as it is, a decision. The next conversation then does not look for it again. You keep a line
yourself with `/remember`, and `/settings memory` shows everything.

| What | Where | When it is read |
| --- | --- | --- |
| Notes of this project, one fact a file | `~/.kleene/projects/<project>/memory/notes/` | The titles in every conversation; a note when it is needed (the `recall` tool finds it by its words) |
| Your own lines for this project (`/remember`) | `~/.kleene/projects/<project>/memory/project.md` | In every conversation |
| You, in every project (`/remember --me`) | `~/.kleene/memory/human.md` | In every conversation |

They are plain text: change or delete them as any file. Keeping something is a change, so the gate judges it; reading
is not. Where code is, the agent searches for each time: a note of that would only grow old.

## Commands of your own

A markdown file in `<project>/.kleene/commands/` or `~/.config/kleene/commands/` is a command named after the
file: `review-security.md` is `/review-security`. Its text is the request, with `$ARGUMENTS` replaced by what
follows the command (or the arguments added after it). A first block names what it is for:

```markdown
---
description: review for security issues
---
Review $ARGUMENTS for injection, secrets in code and unchecked input.
```

The project's command wins over yours of the same name.

## Skills

A skill is a folder `<name>/SKILL.md` of instructions for one kind of work, with the files it uses beside it, as
Claude Code has them; kleene reads the same folders, so a skill written for Claude Code works here. The places, the
first winning over a later one of the same name: `<project>/.kleene/skills/`, `<project>/.claude/skills/`,
`~/.config/kleene/skills/`, `~/.claude/skills/`.

```markdown
---
name: release-notes
description: Write the release notes from the commits since the last tag
---
Read `git log $(git describe --tags --abbrev=0)..HEAD`, group the changes by kind, and write $ARGUMENTS.
```

The agent's instructions name each skill with its description; when the work is one a skill is for, the agent reads
it with its `skill` tool (only then is the whole of it read) and follows it. You can also type it: `/release-notes
NOTES.md`. `$ARGUMENTS` is what follows the name (`$0`, `$1`, … its words), and `${CLAUDE_SKILL_DIR}` the skill's
folder. `disable-model-invocation: true` keeps it to you; `user-invocable: false` to the agent. A skill wins over a
command of the same name.

## Agents of your own

An agent of your own is a markdown file `<name>.md`: its frontmatter says what it is for and what it may use, its
text is its instructions, as Claude Code's subagents are; kleene reads the same folders. The places, the first
winning over a later one of the same name: `<project>/.kleene/agents/`, `<project>/.claude/agents/`,
`~/.config/kleene/agents/`, `~/.claude/agents/`.

```markdown
---
name: reviewer
description: Reviews a change for bugs; use after a change is made
tools: Read, Grep, Glob, Bash
skills: review-checklist
---
You review code. Read the diff, then …
```

As in Claude Code, the main agent gives work to it (`start_agent` with `agent: reviewer`) when the work is one it
is for, writing in its task what it needs to know from the conversation, waits for its report and answers from it.
Name it in a message, `@reviewer look at the uncommitted change`, and the work is given to it (after `@` the
terminal offers your agents first, then the project's files). A flow's steps use your agents too. It works with its instructions after kleene's own, only the `tools` given (all when left out;
`disallowedTools` takes some away), and starts with the instructions of its `skills`. `model`, `effort` and
`fallback` (the models that take over when its model is not there) replace the session's (`inherit`, and Claude's own `sonnet`, `opus`, `haiku`, keep the session's). Tools are named as kleene
names them (`read`, `shell`, `art__guide`, `art` for all of a server) or as Claude Code does (`Read`, `Bash`,
`mcp__art__guide`).

## Flows of your own

A flow is a state machine of your own, `<name>.toml` in `<project>/.kleene/flows/` or `~/.config/kleene/flows/`
(the project's winning): each state gives a task to an agent, one of your own or the general one, and the next
state follows from its report.

```toml
description = "Find the bugs, fix them, have the fix reviewed"
start = "find"

[states.find]
agent = "bug-hunter"            # an agent of your own; left out: the general agent
task = "Find the bugs in: {input}"
next = "fix"

[states.fix]
task = "Fix these bugs: {find}"
next = "review"

[states.review]
agent = "reviewer"
task = "Review the uncommitted fix of: {find}"
on = { approved = "done", changes = "fix" }   # its report ends with `NEXT: approved` or `NEXT: changes`
```

Only you run a flow; the agent is not offered them. `/flow` lists your flows; `/flow fix-bugs calc.py` (or
`/fix-bugs calc.py`) runs one, also in `kleene run "/flow fix-bugs calc.py"`. Each step is a background agent,
shown under its number; Esc stops the flow. Then the agent knows what the flow did, for your next message. In a task, `{input}` is what the flow was given, `{<state>}` the
last report of that state, `{last}` the last report of all. A step's agent starts with its own skills. `done` ends
the flow, and so does a 20th step of its agents (`most_steps` at the top of the file names another number). A flow file that is not right is named when kleene starts.

A state with no `task` waits for a word from outside: your answer, or something that happened elsewhere (a pull
request merged, a ticket closed), told by you or by a program. The flow keeps its run in
`~/.kleene/projects/<project>/sessions/flows/<session>/<run>.json` and stops there. In the session that started it,
`/flow resume <run> <word> [what to add]` continues the run. Use `/resume <session>` to reopen that session.
What you add after the word is that state's report, for the tasks after it. `on` at the top of the file holds words
every waiting state takes, and a waiting state's word may lead `back`, to the state it came from. `/flow` lists the
runs waiting in the current session. Older project-wide runs can still be resumed by their explicit run ID.

In the terminal, answer a paused flow with a displayed word or its number followed by optional details.
For a single transition named `continue`, `reply`, `answer` or `next`, type the clarification directly.
The following task can read it with `{last}`. Tab on an empty line switches between paused runs. Esc returns
to chat and `/flow` brings the choices back. Saved runs are available after reopening their session.
If a report lacks a valid `NEXT`, choose the transition yourself. A reply from an outdated terminal is rejected
if another terminal advanced the flow.

While a flow runs, press Enter to chat with the main model. Type `#3 your clarification` to address agent 3
directly. When the only active step agent asks a question, Enter answers it. The prompt shows who will
receive your message. Dictation still goes to the single active agent.

Use `parallel` for independent tasks. They share the state's agent and model settings. Each counts towards
`most_steps`. The next state runs after all succeed. A failed group stops outstanding siblings.

```toml
start = "check"

[states.check]
parallel = { api = "Review the API for {input}", ui = "Review the UI for {input}" }
next = "summarize"

[states.summarize]
task = "Compare {check.api} with {check.ui}"
next = "done"
```

`{check}` gives the whole JSON object. The same field syntax works for a step returning a JSON object.
For flow reports over 8,000 characters, Kleene saves the full text under the project's `sessions/reports`
directory and keeps the beginning, end and file path in chat context. If saving fails, the full text stays in context.

```toml
start = "fix"
on = { closed = "done" }        # any waiting state: the ticket was closed

[states.fix]
task = "Fix: {input}"
next = "ask"

[states.ask]                    # no task: it waits
on = { approved = "ship", again = "back" }

[states.ship]
task = "Commit and push the fix. What was said: {ask}"
next = "done"
```

A state with `run` in place of a task is a command of your own, with no agent and no model: a program that knows
the facts (are the checks green, is the ticket closed) decides the way, and does what is to be done on the way
(move the ticket, post the draft). It is run in the project as a [hook](configuration.md) is, with `KLEENE_FLOW`,
`KLEENE_RUN`, `KLEENE_STATE`, `KLEENE_FROM` (the state before it), `KLEENE_INPUT` and `KLEENE_REPORT` (the report
before it) in its environment. What it prints is the state's report, and the state after it is `next`, or the one
its last `NEXT: <word>` line names. A command that fails, or names no word the state has, leaves the run waiting
there: `/flow resume <run> again` runs it once more, and a word of the state's told from outside goes on as from
any waiting state.

```toml
most_steps = 60                 # the agents' steps of one run, all its legs together; 20 where none is named

[states.checks]
run = "ci-state"                # prints `NEXT: green`, `NEXT: red`, or nothing yet
on = { green = "review", red = "fix" }

[states.fix]
task = "Fix what the checks say: {checks}"
next = "checks"
most = 3                        # the fourth time it would work, the run goes to `past` instead
past = "ask"
```

An agent's state with `tries = 3` and `failed = "ask"` is tried again: a step whose agent did not finish leaves the
run waiting there for `again`, and after 3 times in a row the run goes to `failed`. Without them such a step ends
the run. A command sees `KLEENE_WORD=again` when it is asked once more, and nothing there the first time.

`most` and `past` bound one state, an agent's or a command's, until a word is told to the run from outside: a
person's say that it goes on counts each state anew (a command's `again` does not); `most_steps` at the top
bounds the agents' steps of the whole run. A command state may lead `back`, as a state that waits may: by a word
told to it, or by the `NEXT: back` it prints. A command is no step of an agent and asks no model; a leg that goes
through 200 states without waiting or ending is stopped.

A state may name its own `model`, `effort` and `fallback`, over its agent's and the session's (`model =
"claude:opus"`, `effort = "high"`, `fallback = ["codex", "cursor:auto"]`); `fallback` at the top of the file is
every state's that names none.

A flow's [hooks](configuration.md) are `flow_start`, `step_start` (what it prints is added to the step's task; when
it fails, the step does not run), `step_end`, `flow_waits` and `flow_end`. With `kleene run --json` the flow's
events are `flow_started`, `flow_step` (a state and its agent; agent `0`: the state's own command), `flow_waits` (its words) and `flow_ended`; a resumed session that has runs waiting says them once, after `kept`, as `flows_waiting` (`runs`, each as a `flow_waits`).
For automation, take the session ID from the `kept` event and resume with
`kleene run --resume <session> "/flow resume <run>@<revision> <word>"`. Use the revision from `flow_waits` to avoid
applying a stale reply. The form without a revision targets the current step. A waiting flow can return exit
code 0. Check `flow_ended.ok` for final success. In command mode, `agent_finished` marks the end of an
agent's work across all turns.

## The project's instructions

`AGENTS.md`, `CLAUDE.md` and the files other agents read for the same purpose are put in the agent's
instructions, with the files they import (`@path`), and followed as your rules. `~/.config/kleene/AGENTS.md`
holds yours for every project.

## Nobody at the screen

`kleene run '<request>'` does one request and prints what it did (`--json`: each event a JSON line; `--then`:
a further message after the turn ends; `kleene run -` reads the request from stdin, so a long one, or one that is
nobody else's to read, stays off the command line). With nobody to ask, the agent does not stop to ask: it takes the reading
the words support and says it, and a step that needs your yes (a push your rules do not allow) is not done and
is said as not done.

`kleene run --commands '<request>'` has a program at its other end, one that keeps its own screens (a server of
a team's work): each event is a JSON line out, and each line it writes in is a command, so it answers what you
would. `{"type":"answer","id":3,"answer":{"type":"yes"}}` answers the question `permission_asked` with id 3
(`no`, `always`, `nobody`); `{"type":"cancel"}` stops the turn; `{"type":"say","text":"…"}` sends a message;
`{"type":"flow","args":"resume <run> approved"}` goes on with a flow; `{"type":"stop_agent","agent":2}`,
`{"type":"shutdown"}`. Once its input is closed, what is asked is answered `nobody`, and the run ends when no turn
and no agent works.

### Limits

A run with nobody to stop it can be given two limits, as `claude -p --max-turns N --max-budget-usd X` has:

```sh
kleene run --json --max-turns 40 --max-budget-usd 2.50 'fix the failing test'
```

`--max-turns <N>` is the most model calls the work on one message may take. A model call is what Claude Code
names a turn; kleene's own turn is the whole work on a message. The calls of the background agents count too,
and so does the turn the main agent takes on an agent's report. Each message has `N` again: each `--then`, each
`say` of `--commands`, each `/flow`. Before call `N+1` the turn stops: what the calls before it asked for has run.

`--max-budget-usd <X>` is the most dollars the model calls of the whole run may cost, all its messages and
background agents together. kleene prices nothing itself: it adds up what each call says it cost, and the call
that passes the budget is the last.

- Claude Code (`claude`, `claude:<model>`) says what its calls cost, at list prices, under a subscription too. It
  says so as its own turn ends, so it is given what is left of the budget (its `--max-budget-usd`) and stops
  itself after the model call that passes it.
- Codex and Cursor tell tokens, not dollars: with them the run says at its start, in a `note`, that the budget
  does not bound it. So it does with a model to fall back on, and with a background agent of another model.
- An endpoint's model is counted where the endpoint says the cost of each call (`usage.cost`, as OpenRouter
  does); the run says at its start that it may not.

A turn that reaches a limit ends as `stopped`, the run ends there (no `--then` after it, no waiting for the
background agents), and `kleene run` exits with 1:

```json
{"type":"turn_finished","result":{"turn":"…","status":"stopped","stop":"max_turns",
 "reason":"the work on this message made 40 model calls, the most it may (max_turns)",
 "answer":"","files_changed":["src/tax.rs"],
 "stats":{"elapsed_ms":61200,"model_calls":40,"tool_calls":57,"tokens_sent":412000,"tokens_received":9100}}}
```

With the budget it is `"stop":"max_budget_usd"` and
`"reason":"the run spent $2.5312 of its budget of $2.5 (max_budget_usd)"`. An answer that came whole from the
call that passed the budget is still the answer: the turn is `done`, and the next message is the one that stops.

Where the model says it, `stats` has `cost_usd`, the dollars the turn's model calls cost, and each `model_usage`
event has the `cost_usd` of its call. Claude Code tells its cost for all the calls of its turn at once, with the
last of them; a turn stopped before that (by `--max-turns`, or by you) has no `cost_usd`, though it cost.

Both are also `KLEENE_MAX_TURNS` and `KLEENE_MAX_BUDGET_USD`, and `"max_turns"` and `"max_budget_usd"` in the
[settings](configuration.md): the option first, then the variable, then the settings. They bound `kleene run`
only: at the screen you stop the agent yourself.
