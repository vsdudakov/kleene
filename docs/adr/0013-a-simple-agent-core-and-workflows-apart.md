# 0013: A simple agent core, and the workflows apart

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-14

## Context

ADR 0012 put every request on one path: the general agent, with the workflows as its helpers. That path still
ran through the workflow machinery. The general agent itself was a workflow (`chat.toml`), run by the same
engine of states and rules as every other workflow. A request was first read by a model call that chose a
workflow, and each layer around the agent could still change what a request did:
- the pull request step;
- the worktrees;
- the carrying on of a stopped workflow;
- the snapshot the agent's run depended on.

In two days of real use and of the bench, the failures came from those layers, not from the agent:
- a pull request step that left `main` unpushed;
- a review that stopped before its first model call;
- a request in a folder of repositories that ended as "no flow `agent`";
- two kleene overwriting each other's workflow files.

## Decision

kleene is a simple agent core. The workflows are a separate crate, outside the core, and come back one at a
time, each only after an A/B on the bench shows it helps.

The core is what Claude Code and Codex are:
- **One chat.** The person's messages go in, events come out.
- **One agent loop.** The loop is:
  1. Ask the model.
  2. Pass each tool call it makes through the permission gate.
  3. Run what the gate allows.
  4. Give the results back to the model.
  5. Repeat until the model answers in words.
- **Background agents.** Started by the agent (`start_agent`) or by the person, they run in parallel.
- **One model and one effort.** Chosen by the person (`/model`, `/effort`, settings) and used for everything.
- **Voice and browser.** The voice is a frontend; the browser is an MCP server. Neither is a workflow.

### The crates

```text
crates/
  kleene-core/    the agent: no terminal, no workflow machinery, no browser
  kleene/         the program: terminal, voice, settings; also starts the MCP servers below
  kleene-flows/   the workflows (state machines) as an MCP server, with their own tests; uses the core's gate
                  as a library; the core does not depend on it
  kleene-bench/   the bench
```

### Inside `kleene-core`

Each module has one job, and depends only on the modules listed before it:

| Module | Its one job |
| --- | --- |
| `events` | The words between the core and a frontend: `Command` in, `Event` out |
| `model` | Talking to a model: Claude Code, Codex, or an OpenAI-compatible endpoint |
| `tools` | What the agent can do: read, edit, shell, search, memory, agents, and the tools of MCP servers |
| `gate` | Whether a tool call may run: the person's rules, the mode, and the person's answer |
| `agent` | The loop of one agent: model, gate, tools, until it answers |
| `chat` | One conversation: its history, its settings, its turns, kept on disk and resumed |
| `agents` | Agents working in parallel, each a `chat` of its own |

Three rules keep the shape:
1. **The core holds no per-request state.** A turn's state lives in the turn and is gone with it.
2. **The core reads no word of the request.** What a request is, is the model's to decide, not code's.
3. **A safety limit only stops; it never redirects.** For example, the same call made three times running, or
   too many steps. The agent is told to stop and say what it did; nothing else runs in its place.

### What is not in the core is an MCP server

The core reaches everything beyond its own tools as an MCP client, the same way it reaches the person's own
servers. Two of kleene's parts become servers of their own:

- **The browser**, `kleene browser mcp`: the bridge to the Chrome extension. It runs as its own process: a
  browser that hangs or fails does not stop the agent. Its calls pass the gate like any MCP tool.
- **The workflows**, `kleene flows mcp`: the crate `kleene-flows`, which holds the old `flow`, `engine`,
  `session` and the artist's tools. Each workflow is a tool of that server (`review`, `fix`, `render`, …).
  A workflow does two things a plain tool does not, and the server keeps both inside the person's limits:
  - **It asks a model.** It does this through MCP *sampling*: the core makes the call, with the one model
    and the one effort the person chose.
  - **It changes files and runs commands itself.** For this it uses the core's gate, as a library, with the
    person's rules. It asks the person through MCP *elicitation*, and the core shows the question as its
    own. A workflow can never do what the gate would refuse the agent.

The person connects a workflow by naming it in the settings. kleene names it there only after a paired A/B
shows it helps (`kleene-bench run ... without=<flow>`), in this order: review, then fix and implement, then
git, then the artist's.

The order of the work:
1. The core, with an MCP client that answers sampling and elicitation.
2. The browser, as a server.
3. The workflows, as a server, one at a time.

## Consequences

- One request costs one model call less: there is no chooser.
- What a request does depends on the model and the tools, as in Claude Code and Codex. A workflow helps only
  where it is called, and its absence costs nothing.
- The bench compares the core against the last baseline at the same model, concurrency and conditions
  (`gate-smoke`, then `gate`). A protected case the core loses is a bug of the core, fixed in the core.
