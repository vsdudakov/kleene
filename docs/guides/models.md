---
title: Models
description: "Which model works: Claude Code, Codex, Cursor's agent, OpenAI's API or your own OpenAI-compatible server."
---

# Models

Kleene works with Codex, Claude Code or Cursor's agent, the terminal agents you are signed in to, or with your own
model behind an OpenAI-compatible API (OpenAI's own, a local server such as llama.cpp, vLLM or Ollama, or a remote
one).

## Choosing

`/model` (or Alt+P) opens a card: **Claude**, **Codex**, **Cursor** or **Local / API**. Claude asks which of its models; an
API asks the endpoint (OpenAI's is offered), the API key, and then lists the endpoint's models to pick from
(type to filter; a model it does not list is taken by its name). At the first start, with no model named
anywhere, the same card comes up by itself; Esc there starts with Codex and asks again next time.

The choice is kept for the next start: `model` and `base_url` in `~/.config/kleene/settings.json`, and the key
in `~/.config/kleene/keys.json` (readable by you alone), under its endpoint's URL: a key is sent to the endpoint
it was given for and to no other. A project's settings that name a model still win in that project.

The key of an endpoint is, in order: `KLEENE_API_KEY` (for the endpoint of `KLEENE_BASE_URL` only), the one
kept for that endpoint, then `OPENAI_API_KEY` for OpenAI's own endpoint only. At OpenAI's API the reply limit is
sent as `max_completion_tokens`, which its reasoning models need; `"tokens_field"` in a model's profile names
another field.

## Your own model

```sh
export KLEENE_BASE_URL=http://127.0.0.1:18000/v1
export KLEENE_MODEL=<the name the server serves it under>
```

The server must stream chat completions and call tools. `/model` → Local / API lists what it serves.

## Claude Code, Codex and Cursor

Instead of an endpoint, Kleene can ask the terminal agents you are signed in
to, run headless (`claude -p`, `codex exec`, `cursor-agent -p`), one process a model call:

```sh
kleene --model claude            # claude:auto: the model each request needs
kleene --model claude:default    # the model Claude Code itself picks
kleene --model claude:opus       # or KLEENE_MODEL=claude:opus
kleene --model codex             # codex:auto; codex:default, codex:<model>
kleene --model cursor            # cursor:auto; cursor:default (Cursor's own Auto), cursor:<model>
```

With `auto`, a light model (Haiku; `gpt-6.2-sol`) is first asked one short
question, how hard the request is, and the whole turn is then the work of one
model, at one effort unless you set yours:

| The request | Claude | Codex | Cursor | Effort |
| --- | --- | --- | --- | --- |
| small: a greeting, a short question, a commit | Haiku | `gpt-6.2-sol` | light | `low` |
| usual: a fix, a small feature, an explanation | Sonnet | `gpt-6.2-sol` | medium | `medium` |
| hard: a review, an unclear bug, a wide change | Opus | `gpt-6.3-astra` | heavy | `medium` |
| hardest: long work with many dependent parts | Fable | `gpt-6.3-astra` | heavy | `high` |

Cursor's models come in pools of like strength, one model of each provider in each, its effort in its name:
light `claude-haiku-5-5-low`, `gpt-6.2-sol-low`, `gemini-3.8-flash-low`; medium `claude-sonnet-5-5-medium`,
`gpt-6.2-sol-medium`, `gemini-4-neon-medium`; heavy `claude-opus-5-5-high`, `gpt-6.3-astra-high`,
`gemini-4-neon-high`. The first of a pool works; the others stand in for it.

The footer shows the choice while the turn runs (`claude:auto → opus`). Each
background agent's task is judged by itself. A model your plan has none of left
(or never had) is passed over for the next of its pool, then of a stronger pool,
and not asked again for ten minutes; the question is then asked of the next
light model. A model that
fails at the work (one check still failing after three edits, or the same call
made on and on) gives way in your next message to the next stronger one, until
the work is done; a line says which takes over and why. The question
takes a call of its own before each turn: about two seconds with Claude, four
with Codex. To do without it, name a model.

The footer also shows what is left of your plan and when each limit resets:
`5h 60% left, resets in 2h 10m · week 19% left, resets in 2d 0h`. Claude Code
and Codex tell a share, not a number of tokens, and telling it spends none. It
is asked at the start, after a turn (at most once a minute) and every ten
minutes; with an API key there is no plan, and nothing is shown. Cursor's agent
tells no plan: nothing is shown for it.

`/model claude:sonnet` switches in a running terminal. The agent is used as a
model only: its own tools, settings, hooks and MCP servers are left out,
kleene's tools are offered to it, and a call it makes is read from its output
and run by kleene under kleene's permissions. Each call sends the conversation
again as a transcript, so it costs the agent's allowance like any use of it.
Codex reports no token count for a reply that calls tools, and neither agent
takes a reply limit: `max_tokens` is not applied. Scripted tests cover the
agents' recorded output.

Cursor's agent works in an empty folder of its own with a settings folder of
its own (`CURSOR_CONFIG_DIR`), kleene's tools its one MCP server
(`.cursor/mcp.json`), so none of your Cursor hooks, plugins or MCP servers
apply; your sign-in does. Its own tools are left out by
`--allowed-tools mcp_tool_call`, an option Cursor marks as internal: a later
version may drop it. Cursor shows its model a server's tools by name only, so
kleene puts their arguments in what it sends. It is kept in one turn across the
calls, as Claude Code and Codex are; Cursor gives up on a call after 60 seconds,
so a longer one (a build, a question to you) ends its turn, and the next call
starts it anew with the whole conversation. It is given the pictures of the
conversation by `--image`, another option Cursor hides from `--help`, as it
starts, and a picture a tool shows (`read` of a PNG) in the tool's result, in
the same turn. The effort is
the one in the model's name. Its calls are billed to the Cursor plan (or
team) you are signed in with.

## A reply cut off at the token limit

A reply that reaches its token limit (16,384, or the `max_tokens` of the model's
profile) does not end the turn: the model goes on from where it stopped, and you
read one whole answer. A call cut off inside its arguments is never run; the
model makes it again, shorter. After four cut replies running the turn stops and
says that the answer is not whole. Claude Code goes on by itself first; Codex
tells no such end, and its own error is shown.

## Pictures

A model that sees is shown pictures: `read` of a picture file (PNG, JPEG, GIF,
WebP and what macOS's `sips` converts) shows it, and so does a picture put in
the message: Ctrl+V pastes the clipboard's (Alt+V on Windows; on Linux by
`wl-paste` or `xclip`), and its file can be dropped on the terminal. It is
`[Image #1]` in the input, and Backspace takes it out whole. `claude`, `codex` and `cursor` always see; an
endpoint's model does when its profile says `"vision": true`. A copy no longer
than 1568 px is kept under `.kleene/images/` and only such a copy is ever sent;
the last eight pictures of a conversation go with a request.

## Agents in parallel

The agent may start agents in the background for parts of the work that do not depend on each other
(`start_agent`, and `agent_result` for what one found; it lists, tells and stops them too); you can too, with `/bg <task>`. At most four work at once, each on the model and effort chosen for the main agent; `/agents` lists them.
