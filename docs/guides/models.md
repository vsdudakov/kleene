---
title: Models
description: Which model works: an OpenAI-compatible endpoint, Claude Code or Codex.
---

# Models

Kleene works with Codex or Claude Code, the terminal agents you are signed in to, or with your own model behind
an OpenAI-compatible API (a local server such as llama.cpp, vLLM or Ollama, or a remote one). With no model named
it uses Codex.

## Your own model

```sh
export KLEENE_BASE_URL=http://127.0.0.1:18000/v1
export KLEENE_MODEL=<the name the server serves it under>
```

The server must stream chat completions and call tools. `/model` lists what it serves and says which model is in use.

## Claude Code and Codex

Instead of an endpoint, Kleene can ask the terminal agents you are signed in
to, run headless (`claude -p`, `codex exec`), one process a model call:

```sh
kleene --model claude            # Claude Code's own default model
kleene --model claude:opus       # or KLEENE_MODEL=claude:opus
kleene --model codex             # Codex's default; codex:<model> names one
```

`/model claude:sonnet` switches in a running terminal. The agent is used as a
model only: its own tools, settings, hooks and MCP servers are left out, the
workflow step's tools are offered to it, and a call it makes is read from its
output and run by Kleene's engine under Kleene's permissions. Each call sends
the conversation again as a transcript, so it costs the agent's allowance like
any use of it. Codex reports no token count for a reply that calls tools, and
neither agent takes a reply limit: `max_tokens` is not applied. Scripted tests
cover the agents' recorded output; `cargo test -p kleene-core --test agents_live
-- --ignored` asks the agents themselves.



## Pictures

A model that sees is shown pictures: `read` of a picture file (PNG, JPEG, GIF,
WebP and what macOS's `sips` converts) shows it, and a picture a message names
by its path is shown with the message. `claude` and `codex` always see; an
endpoint's model does when its profile says `"vision": true`. A copy no longer
than 1568 px is kept under `.kleene/images/` and only such a copy is ever sent;
the last eight pictures of a conversation go with a request.

## Agents in parallel

A large piece of work is handed out to agents that run at once (`--agents N` is how many; `--no-split` keeps
everything in one). When that happens depends on the model:

| Model | Given agents of their own for |
| --- | --- |
| A served model | Any two independent parts, any review of more than a few files: its context is small and its server answers many at once |
| Claude Code, Codex | A review of 15 files and more, a task of four parts and more: each agent is a program that reads the project again |
