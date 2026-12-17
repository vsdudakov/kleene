# kleene for Chrome

Lets kleene, in your terminal, use this browser: open tabs, read pages, click, type, take screenshots. It works
only in its own cyan **kleene** tab group; your other tabs are never read or touched.

## Install

```sh
kleene browser install   # writes the extension to ~/.config/kleene/extension and says how to load it
```

Then in Chrome: `chrome://extensions` → Developer mode → **Load unpacked** → that folder. Or take
`kleene-extension-<version>.zip` from a release, unpack it, and load the folder in it. After kleene is updated,
`kleene browser install` again and ↻ on the extension's card. Chrome lets no program install an extension by
itself: this one click is yours. The extension's id is
`jabbdhnnjliklkdnbkiedhmdfpjhgpjd` (fixed by the key in `manifest.json`).

## How it works

The browser is built into kleene: from the start of a conversation kleene listens on the first free port of
18760–18769 on 127.0.0.1. Its tools are deferred: the model is offered them once it loads them with `load_tools`. The extension's service worker connects to all
of them, so every kleene that uses the browser has it. kleene takes a connection only from this extension (its
`Origin`), so no web page can drive the browser through it.

Tools (kleene names them `browser__<tool>`): `tabs`, `open`, `navigate`, `read`, `find`, `click`, `type`,
`press`, `scroll`, `screenshot`, `wait`, `javascript`, `close`. Reading tools run without asking; the others are
asked about as kleene's mode says (auto runs them, manual asks).

Clicks and typing are DOM events from a content script, not the debugger: a page that only trusts real input may
ignore them. `javascript` runs in the page's own world and a strict content security policy may forbid it.

`web_search` goes through it too: `search` opens DuckDuckGo (Google, when that gives no results) in a tab of the group,
behind yours, reads the results as soon as they are on the page and closes it. An engine that asks whether a person is
searching is skipped for 5 minutes; a page of cookie consent is told apart. The search is made as you, and is in the
browser's history.

## Several Chrome profiles

Load the extension in each, and give each a name in the extension's window (click its icon). kleene is connected to all
of them at once and works in the one named: "look at the board in my work profile".
