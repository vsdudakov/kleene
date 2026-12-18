# 0020: kleene and its extension prove themselves to each other with a secret

Status: accepted
Date: 2026-12-18

## Context

The extension connected to whatever listened on a port of 18760–18769 and did what it was asked: open a page, read
it, run a script in a tab where the person is signed in. Only kleene checked the other end (the extension's
`Origin`). Any program on the computer, another user's too, could listen there and drive the person's browser.
The `Origin` check also names Chrome's fixed extension id; in Firefox each installation has an id of its own, so
there was nothing to check it against. All kleenes shared one tab group, found by its title: one listed, moved and
closed another's tabs.

## Decision

- **A secret of the person's own.** `kleene browser install` makes it once (`browser-token` in the settings folder,
  the person's alone to read) and writes it beside the extension (`token.json`). It is never sent.
- **Both ends prove themselves before anything is asked or done** (`browser.rs`, `extension/link.js`): the extension
  says a nonce, kleene answers with its HMAC-SHA256 under the secret and a nonce of its own, the extension answers
  that one. The extension leaves what does not prove itself; kleene asks nothing of, and reads no answer from, what
  does not. A connection is still taken only from an extension's `Origin` (Chrome's fixed id, any of Firefox's),
  which no web page can set.
- **No pairing by hand.** An extension not written out by `kleene browser install` has no secret and connects to
  nothing; the release has no archive of it.
- **A tab group for each kleene**, kept by the group's id under the session kleene names for its browser servers
  (`KLEENE_BROWSER_SESSION`): a kleene and its agents share theirs, two kleenes never touch each other's tabs.
- **Firefox** (139 or later) loads the same extension with a manifest of its own (`manifest.firefox.json`: a
  background script, an id, a content security policy that lets it reach 127.0.0.1): `kleene browser install
  firefox`, to `extension-firefox`. `kleene browser install` alone is Chrome's.
- A background agent starts a browser server, and takes a port, when it first calls a browser tool
  (`mcp::afresh`); a server stopped under a call is started anew at the next; every call waits for the extension
  while it may still be on its way.

## Consequences

- A program that only listens on a port, or only connects to one, gets nothing.
- The extension before this one (0.1.3) proves nothing: kleene says to run `kleene browser install` and reload it.
  A kleene before this one is not obeyed by the new extension: the two versions cannot share a browser.
- What can read the person's own files can read the secret; such a program has their browser's profile anyway.
- Firefox was not at hand: its part is checked by the tests of the shared code and by reading, not in a Firefox.
  Unsigned, it is loaded as a temporary add-on and is gone when Firefox closes; one that stays needs Mozilla's
  signature, which then needs another way to hand it the secret (native messaging).
- Safari is not taken: it needs an app around the extension, Apple's signature, and has no tab groups for
  extensions.
