# 0009: The browser is an MCP server the extension connects to

Status: superseded by [0011](0011-the-browser-is-built-in-and-deferred.md)

## Context

A person's work reaches web pages kleene has no API for: an admin screen, a dashboard behind a login, a form.
Claude Code has Claude in Chrome for this. kleene already takes tools from MCP servers (`"mcp"` in settings);
what it lacked was a way to reach the person's own Chrome, with their sign-ins, without a browser of its own.

## Decision

`kleene browser` is an MCP server on its streams, started by kleene like any other (`kleene browser install`
names it in `~/.config/kleene/settings.json`). It listens on the first free port of 18760–18769 on 127.0.0.1.
The extension (`extension/`, Manifest V3) keeps a WebSocket to every one of those ports, so each running kleene
has the browser; a call is `{"id", "tool", "args"}`, the answer `{"id", "result" | "error"}`.

- Only the extension may connect: the server checks the `Origin`, `chrome-extension://<id>`, which a web page
  cannot set. The id is fixed by the public key in the manifest.
- kleene works only in its own `kleene` tab group. The person's other tabs are never listed, read or touched.
- Reading tools (`tabs`, `read`, `find`, `screenshot`, `wait`) say `readOnlyHint`, and run without asking; the
  rest are asked about as the mode says. Nothing new is needed in kleene's gate.
- Pages are read and driven by a content script (`chrome.scripting`): text, interactive elements with refs,
  DOM events for clicks and typing. Not the debugger: no banner over every page, at the cost of untrusted
  events. A screenshot is saved to a file, since kleene's MCP client reads text.
- No native messaging host: it would need its own install per browser and a second process between Chrome and
  kleene; a local WebSocket checked by origin is one process and one step to install.

## Consequences

The service worker stays awake while a connection talks (a ping every 20 s, Chrome 116+), and is woken every
30 s by an alarm to look for a kleene when none is connected. A page that only trusts real input may ignore the
clicks, and `javascript` fails where a page's content security policy forbids it.
