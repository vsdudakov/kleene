# Architecture

kleene is one agent in one loop, as Claude Code and Codex are. The agent core, `kleene-core`, knows no
terminal: a frontend (the terminal, `kleene run`, the voice, the bench) sends it commands and shows its
events. Why it is this simple: [ADR 0003](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0003-no-workflows-the-agent-alone.md).

## Components

```mermaid
flowchart TD
    UI[Terminal / kleene run / voice / bench] -->|commands| Chat
    Chat -->|events| UI
    Chat --> Agent[The main agent: one loop a turn]
    Agent --> Model[Model: Claude Code, Codex, an OpenAI-compatible endpoint]
    Agent --> Gate[Gate: rules, hooks, mode]
    Gate --> Tools[read, edit, write, glob, grep, shell, todo, remember, recall, fetch]
    Gate --> MCP[MCP client]
    MCP --> Browser[kleene browser mcp]
    MCP --> Art[kleene art mcp]
    MCP --> Yours[The person's servers]
    Agent --> Agents[Agents in the background, four at once: general, or one of the person's own]
    UI -->|/flow| Flow[A flow of the person's own: each step an agent in the background]
    Flow --> Agents
    Agents --> Gate
```

- **The chat** (`chat.rs`) is one conversation of the person's with the main agent: the system prompt (the
  agent's instructions, the project's AGENTS.md or CLAUDE.md, the memory), the messages, what each turn changed.
  `session.rs` runs it on a thread of its own, driven by `events::Command`s.
- **The agent** (`agent.rs`) is the loop of one turn: ask the model, run the tool calls it makes (calls that do
  not depend on each other together), give it the results, until it answers without a tool call.
- **The model** (`model/`) is Claude Code or Codex run headless under the person's own login, or an
  OpenAI-compatible endpoint with tool calling. Every agent runs on the model and effort the person chose;
  with `claude:auto` or `codex:auto` (`auto.rs`, ADR 0006) each turn runs on the one its request needs.

## A turn

```mermaid
sequenceDiagram
    participant P as Person
    participant C as Chat
    participant A as Agent
    participant G as Gate
    participant T as Tool
    P->>C: a message
    C->>A: the turn
    loop until the model answers without a tool call
        A->>A: ask the model
        A->>G: each tool call
        G-->>P: ask, when the rules want it
        G->>T: run it, or refuse the step
        T-->>A: the result
    end
    A-->>C: the answer, the files the turn changed
    C-->>P: events: tools, thoughts, the answer
```

A message the person adds while the agent works is answered at its next step. Esc stops the turn at once, whatever it waits on,
and gives back a message not yet read. Ctrl+B sends the command, the MCP call or the agent the turn waits on to the
background, and the turn goes on; a background agent has the same, for what it is told and for Ctrl+B in its view. Ctrl+X Ctrl+S has the message read at once: what can move to the background moves, and what cannot
is stopped.

## The gate

Every tool call is judged before it runs (`gate/`), in this order:

1. Refused earlier this turn: a publication the person, a rule or a hook refused is not made another way.
2. A deny rule of the person's: refused, whatever the mode.
3. Plan mode: nothing that changes anything. The plan is presented by a tool (`present_plan`), and the person's yes
   changes the mode: the same turn then carries it out.
4. A publication (a push, a pull request, a comment): allowed by a rule or an "always", else the person is
   asked. With nobody to ask, it is not made; what a rule allows still goes.
5. The mode: auto runs commands and changes but what cannot be undone (`gate/danger.rs`); accept-edits runs changes
   of files, plain file commands too (`gate/editing.rs`); manual asks.
6. An allow rule or an "always".
7. The person.

Only the person's bare "no" or Esc stops the turn. A rule, a hook or nobody to ask refuses the one step: the
agent goes on and says what was not done. Rules are `Tool(pattern)`: `Shell(git push:*)` (a prefix),
`Shell(git push *)` (that command with any arguments or none). An allow rule covers a compound command only part
by part, what reads aside, and git's own options (`-C`, `-c`, `--git-dir`) do not hide the subcommand. A question
offers this once, this very command, or, where it can be told, every command of its kind.

## Tools

| Tool | What it does |
| --- | --- |
| `read` | A file, its lines numbered (a picture is shown to the model) |
| `edit` | Replaces text copied exactly from the file |
| `write` | Creates a new file |
| `glob`, `grep` | Files by name; lines by pattern |
| `shell` | A command in the project, with a timeout; in a sandbox with `--sandbox` (macOS; Linux with `bwrap`; Windows with `busybox`, the writes, but neither deleting and renaming nor the network; elsewhere it runs as it is, and kleene says so) |
| `todo` | The task list of long work |
| `remember` | Kept for the next conversations: a note of the project, or a line about the person |
| `recall` | The project's notes that are about something, found by their words |
| `fetch` | A web page |
| `web_search` | What a search in the person's Chrome finds, when kleene's extension is installed; without Chrome, what the program of the agent's model (Claude Code, Codex, Cursor's agent) finds with its own search, in a run of its own. None when `search` is `off` |
| `start_agent`, `agent_result` | An agent in the background (with `agent`, one of the person's own); its report |
| `list_agents`, `tell_agent`, `stop_agent` | The background agents: listed, told more while they work, stopped one or all |
| `skill` | A skill's instructions, when there are skills |
| `load_tools` | Offers the model the tools of an MCP server, which it is not offered until then |
| `present_plan` | In plan mode: the plan, for the person to approve |

Skills, agents and flows of one's own are files the person or the project writes ([ADR 0005](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0005-skills-agents-and-flows-of-ones-own.md)):
`skills.rs`, `subagents.rs` and `flows.rs` read them, and the person's commands (`crates/kleene/src/commands.rs`) are read
the same way: `own_files.rs` walks the folders (the first of a name wins) and reads a file's front matter. As in Claude Code, a skill (`skill`) and an agent of one's
own (`start_agent`'s `agent`) are offered to the model, each with what it is for; a message that names an agent
with `@` is read with a note that the work is to be given to it (`subagents::noted`). A flow is run only by the person (`/flow <name> <input>`, `Command::Flow`, `Chat::flow`), as a turn of
the main agent's place: it is no engine of its own, it starts background agents one after another and reads each
report's last `NEXT:` line to choose the next state; the conversation then keeps what it did.

Before a change, the file is kept as it was: `/rewind` puts back the files and the conversation of the turns
from the one named on. What a shell command will change is not known beforehand, so `touched.rs` looks at the
project before it and after it: of a file Git has unchanged it notes the object, and reads it from Git if the command
changed the file; any other file is copied before the command, once for as long as it stays the same. Git is only
read. The copies are in one temporary file with no name, gone when the program ends.

## MCP

The MCP client (`mcp/`) starts each server, lists its tools as `<server>__<tool>`, and answers a server's
question (elicitation) by asking the person: yes or no, or in words. A tool the server marks read-only is
judged as reading; every other as a command. Each background agent opens its own connections, so two agents
never wait for one server.

kleene's own servers are this same program:

- `kleene browser mcp`: the person's Chrome, through the extension (`browser__open`, `browser__read`, …).
- `kleene art mcp` (`crates/kleene-art`): an artist's tools: Blender run, models measured,
  shown, baked and rendered, pictures generated or cut out, Unity projects read and run. The agent measures and
  looks at what it made before it says the work is done. [An artist's work →](guides/artist.md)
  Its code lies by the program each part is done with: `blender/` (a Blender run without its window, its scripts,
  and `live.rs`, the bridge into the Blender a person has open), `unity/`, `godot/`, `pictures/`, `models/`. A
  program is known by one of two interfaces (`product.rs`): an `Engine` (a project read as files, the engine run
  without its window) or an `Editor` (an open program with kleene's bridge in it); the tools `<engine>_check`,
  `<engine>_run`, `<editor>_look` and `<editor>_live` are made from them in `tools/`, so another engine or editor
  is one more implementation.

## What is kept

| | Where |
| --- | --- |
| Conversations | `~/.kleene/projects/<project>/sessions/` (`/resume`, `--continue`, `--resume <id>`) |
| Memory | `~/.kleene/memory/` (the person's), `~/.kleene/projects/<project>/memory/` (the project's) |
| Commands of the person's | `<project>/.kleene/commands/`, `~/.config/kleene/commands/` |
| Skills | `<project>/.kleene/skills/`, `<project>/.claude/skills/`, `~/.config/kleene/skills/`, `~/.claude/skills/` |
| Agents of one's own | `<project>/.kleene/agents/`, `<project>/.claude/agents/`, `~/.config/kleene/agents/`, `~/.claude/agents/` |
| Flows | `<project>/.kleene/flows/`, `~/.config/kleene/flows/` |
| Worktrees the agent makes | `<project>/.kleene/worktrees/<name>`, branch `worktree-<name>` |
| Folders the person trusts | `~/.config/kleene/trusted.json` |
| Settings | `~/.config/kleene/settings.json`, the file `KLEENE_SETTINGS` names, `<project>/.kleene/settings.json` |

The layout of the conversations' folder (the conversations, the questions asked, the flows' waiting runs, a
flow's long report) is known to `sessions.rs` alone (`sessions::Kept`, which a chat is given in its `Setup`); the
files of the waiting runs are read and written by `flows/runs.rs`. A frontend reads none of them: the core tells
it what is kept (`Event::Kept`, `Event::FlowsWaiting`).

The settings files are read in one place, `settings_files.rs` (each file's JSON, and a setting with a later
file's over an earlier one's): the rules, the hooks, the MCP servers, the program's own settings
(`crates/kleene/src/settings.rs`, with the person's trust, keys, voice files and old folders in `settings/`) and
the artist's tools take theirs from it.

`KLEENE_CONFIG_DIR` names another folder in place of `~/.config/kleene`. Two kleene on one computer share
nothing but what the person keeps.

## Quality

Scripted models test the loop, the gate, rewind, background agents and MCP. They do not show that a real model
does the work well: that is measured on the bench, on isolated inputs with known outcomes, against a reference
at the same model and concurrency
([ADR 0001](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0001-quality-is-measured-on-isolated-inputs.md),
[Benchmarks](guides/benchmarks.md)).
