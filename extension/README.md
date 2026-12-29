# kleene for Chrome and Firefox

Lets kleene, in your terminal, use this browser: open tabs, read pages, click, type, take screenshots. It works
only in its own cyan **kleene** tab group; your other tabs are never read or touched.

## Install

```sh
kleene browser install   # writes the extension to ~/.config/kleene/extension and says how to load it
```

Then in Chrome: `chrome://extensions` → Developer mode → **Load unpacked** → that folder. After kleene is updated,
it writes these files anew and the extension loads itself again. For Firefox (139 or later):
`kleene browser install firefox`, then `about:debugging` → This Firefox → **Load Temporary Add-on** →
`manifest.json` in `~/.config/kleene/extension-firefox`.

Load it from the folder kleene writes, not from this one: kleene puts the browser's manifest there
(`manifest.chrome.json` or `manifest.firefox.json`, as `manifest.json`) and the secret the extension proves itself
with (`token.json`). Without the secret it connects to nothing. Chrome lets no program install an extension by
itself: this one click is yours. The extension's id is
`jabbdhnnjliklkdnbkiedhmdfpjhgpjd` (fixed by the key in `manifest.chrome.json`).

## How it works

The browser is built into kleene: from the start of a conversation kleene listens on the first free port of
18760–18769 on 127.0.0.1. Its tools are deferred: the model is offered them once it loads them with `load_tools`. The extension's service worker connects to all
of them, so every kleene that uses the browser has it, each in a tab group of its own. Before anything is asked or
done each side proves to the other that it has the secret `kleene browser install` made (an HMAC of the other's
nonce; the secret is never sent): the extension obeys no other program that listens on a port, and kleene asks
nothing of what merely connects. No web page can connect at all (the `Origin` is an extension's).

Tools (kleene names them `browser__<tool>`): `tabs`, `open`, `navigate`, `read`, `find`, `click`, `hover`, `type`,
`press`, `scroll`, `screenshot`, `wait`, `javascript`, `console`, `network`, `close`. Reading tools run without asking; the others are
asked about as kleene's mode says (auto runs them, manual asks).

In Chrome the extension attaches to kleene's tabs with the browser's debugging protocol (`debug.js`): clicks, keys
and typing are the browser's own input, the console and the requests are kept for kleene to read, a screenshot is
taken without bringing the tab to the front, and a dialog is answered. Chrome shows its bar while a tab is attached
to. Firefox has no such protocol for extensions: there the input is DOM events from a content script (`page.js`),
which a page that only trusts real input may ignore.

`web_search` goes through it too: `search` opens DuckDuckGo (Google, when that gives no results) in a tab of the group,
behind yours, reads the results as soon as they are on the page and closes it. An engine that asks whether a person is
searching is skipped for 5 minutes; a page of cookie consent is told apart. The search is made as you, and is in the
browser's history.

## Several Chrome profiles

Load the extension in each, and give each a name in the extension's window (click its icon). kleene is connected to all
of them at once and works in the one named: "look at the board in my work profile".
