---
title: MCP clients
description: Connect kleene to MCP servers, and serve its own tools as one.
---

# MCP clients

Configure clients in either settings file. Tool names and argument schemas come
from the server, including all `tools/list` pages. A server is a program
kleene starts (`command`, `args`, `env`) or one that is running already (`url`,
`headers`: MCP over HTTP). `$NAME` in `args`, `env`, `url` and `headers` is
taken from kleene's own environment, so a token is named in the file and never
written in it. `{"off": true}` in the project's file turns off a server the
person's file names.

```json
{"mcp":{"tracker":{"url":"https://mcp.example.com/mcp","headers":{"Authorization":"Bearer $TRACKER_TOKEN"}}}}
```

A server should mark its observational tools with `readOnlyHint`. Git is not a
service: a request for it (a commit, a branch, worktrees, history) is done with
the project's own `git`, whatever is connected. A pull request named by its
link is reviewed through a connected client when there is one; without one its
diff is fetched with GitHub's `gh`, and the review is of the diff alone, since
its source is not checked out.
