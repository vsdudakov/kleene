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
{"mcp":{"git":{"command":"/path/to/your/git-mcp-server","args":[]}}}
```

The Git client must expose the operations you request and mark observational
tools with `readOnlyHint`. Other services use the same client mechanism. Kleene
has no Git CLI fallback for these service operations. PR review obtains its diff,
base/head identifiers and source through MCP; local diff inspection still reads
the local Git repository.
