# 0021: In Chrome kleene acts with the browser's own input, and reads the console and the requests

Status: accepted
Date: 2026-12-18

## Context

kleene clicked and typed by making the page's events in a content script. A page can tell such events from a
person's (`isTrusted`), and some ignore them; a rich editor did not take a value set from outside as typing; a menu
that opens under the mouse could not be opened; a dialog a page opened stopped it. A screenshot brought the tab to
the front, over what the person was doing. And the first thing checked after a change to a web app, its console
and its failed requests, could not be read at all. Claude in Chrome does all of this through the browser's
debugging protocol.

## Decision

- In Chrome the extension attaches to a tab of kleene's with `chrome.debugger` at its first use
  (`extension/debug.js`); a tab is opened empty and attached to before its page is asked for, so nothing of its
  load is missed. The browser shows its bar ("kleene started debugging this browser") while a tab is attached to;
  a kleene that is gone lets go of its tabs.
- **Input is the browser's own**: `click` (an element or a point, twice, another button), `hover`, `type` (one
  insertion where the focus is, over what was selected), `press` (a key or a chord). Where it would not reach the
  element (something lies over it; a list of options, a date) the page's events are made as before.
- **`console` and `network`** give what the tab logged, threw and requested since kleene opened it: the last 500 of
  each, by a pattern, the errors or the failed alone.
- **`screenshot`** is taken where the tab is, a pixel for each of the page's own, so a point of it is a point
  `click` takes. **`javascript`** waits for a promise and is not held back by the page's content security policy.
- **A dialog** (alert, confirm, prompt) is answered with OK, and said in the result of the call that met it.
- Firefox gives an extension no such protocol: there kleene acts by the page's events as before, a screenshot
  brings the tab to the front, and `console`, `network`, `hover` and a click at a point say they cannot be had.

## Consequences

- Tried in a Chromium with the extension loaded (2026-12-18), on a page made for it: a click the page trusts,
  typing into a field and into an editable block, a menu opened by the mouse, a confirm answered, a promise waited
  for, the console with a thrown error, a request answered 404, and a click, typing and a screenshot on a tab behind
  another. Not measured on the bench.
- The browser's bar is shown while kleene works in a tab, as with Claude in Chrome. The extension asks for one more
  permission, `debugger`.
- A dialog is always answered with OK: a page that asks "delete?" gets a yes. The model is told what was asked.
- Still not read: frames and shadow roots (TASKS).
