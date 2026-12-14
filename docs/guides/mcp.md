---
title: MCP clients
description: Connect kleene to MCP servers, and the servers kleene starts of its own.
---

# MCP clients

Configure clients in either settings file. Tool names and argument schemas come
from the server, including all `tools/list` pages; each tool is offered to the
agent as `<server>__<tool>`. A server is a program kleene starts (`command`,
`args`, `env`) or one that is running already (`url`, `headers`: MCP over HTTP).
`$NAME` in `args`, `env`, `url` and `headers` is taken from kleene's own
environment, so a token is named in the file and never written in it.
`{"off": true}` in the project's file turns off a server the person's file
names.

```json
{"mcp":{"tracker":{"url":"https://mcp.example.com/mcp","headers":{"Authorization":"Bearer $TRACKER_TOKEN"}}}}
```

A server should mark its observational tools with `readOnlyHint`: a tool so
marked reads, and any other is a command, asked about as one. A server may ask
the person a question while it works (`elicitation/create`); kleene asks it and
answers with what was said, or cancels when there is nobody to ask.

kleene starts two servers of its own, from its own program:

| Server | Tools | Leave it out |
| --- | --- | --- |
| `kleene browser mcp` | `browser__…`: your Chrome, through kleene's extension | `KLEENE_NO_BROWSER=1` |
| `kleene art mcp` | `art__…`: pictures, Blender, Unity, and the brief an artist's work is accepted on | `KLEENE_NO_ART=1` |

Git is not a service: a request for it (a commit, a branch, history) is done
with the project's own `git`, whatever is connected. A pull request named by
its link is read with GitHub's `gh`.
