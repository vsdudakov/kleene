---
title: Your browser
description: "Let kleene use your own Chrome: install the extension, and what it can do there."
---

# Your browser

kleene can use **your own Chrome**, with your sign-ins: open your app, click through it, type, read the page and
take screenshots. It works only in its own cyan **kleene** tab group; your other tabs are never read or touched.
For full-stack work this closes the loop: change the code, run the tests, open the page, and check what you would
check.

## Install the extension

```sh
kleene browser install
```

This writes the extension bundled with your kleene to `~/.config/kleene/extension` (on Windows,
`%USERPROFILE%\.config\kleene\extension`). Then, once, in Chrome:

1. Open `chrome://extensions`.
2. Turn on **Developer mode** (top right).
3. Click **Load unpacked** and choose that folder.

Chrome does not let any program install an extension by itself, so this one click is yours. After kleene is
updated, run `kleene browser install` again and press ↻ on the extension's card. Edge, Brave, Arc and other
Chromium browsers load it the same way.

Or take `kleene-extension-<version>.zip` from a [release](https://github.com/vsdudakov/kleene/releases/latest),
unpack it, and load the folder inside it.

The extension's id is `jabbdhnnjliklkdnbkiedhmdfpjhgpjd`.

## What it can do

The browser is built in and deferred: its tools are loaded only when a task needs them. They are named
`browser__<tool>`:

| Tool | What it does |
| --- | --- |
| `tabs`, `open`, `navigate`, `close` | The tabs of its group: list, open, go to a URL, close |
| `read`, `find` | The page as text; elements by what they say |
| `click`, `type`, `press`, `scroll` | Act on the page |
| `screenshot` | What the page looks like, for the model to see |
| `wait`, `javascript` | Wait for something; run a script in the page |

Reading tools run without asking. The others follow your mode: auto runs them, manual asks first.

## How it connects

From the start of a conversation kleene listens on the first free port from 18760 to 18769 on 127.0.0.1, and the
extension connects to each kleene there; the model is offered the browser's tools once a task needs them. A connection is taken only from this extension (its `Origin`), so no
web page can drive your browser through kleene. Several kleene at once each get the browser.

Clicks and typing are DOM events from a content script, not the debugger: a page that trusts only real input may
ignore them. `javascript` runs in the page's own world, and a strict content security policy may forbid it.

`KLEENE_NO_BROWSER=1` turns the browser off.
