# 0002: The browser is built in and deferred

Status: accepted

## Context

Only kleene uses the browser: the agents kleene runs (Codex, Claude Code) already reach every kleene tool through
the server kleene gives each of their calls. A browser MCP server of its own would be a second process and a second
protocol between kleene and the extension, and its tools would be in every request, wanted or not.

## Decision

The browser is one of kleene's own tools (`tools/browser.rs`), and deferred as Claude Code defers a connector:

- The model has `tool_search`, whose description names the deferred connectors (the browser, and any MCP server
  with `"defer": true`). A search starts what it reaches; the browser starts listening on the first free port of
  18760–18769 only then. The tools found are offered from the next call on, as `browser__<tool>`.
- The extension talks to kleene over a local port, with the `Origin` check, a tab group for each kleene and the
  read/act split of its tools; the two prove themselves to each other with a secret
  ([0009](0009-kleene-and-its-extension-prove-themselves.md)). Chrome and Firefox are supported.
- `kleene browser install` prints the extension's folder.

## Consequences

- One process: no MCP server between kleene and Chrome, and the browser is always kleene's own version.
- Requests carry the browser's tools only once a task has looked for them.
- Other agents cannot use the browser through `kleene browser` as an MCP server; that would be a thin MCP
  wrapper over the built-in tools, if it is ever wanted.
- A Codex or Claude Code session restarts when a search adds tools, since its tool list is set when it starts.
