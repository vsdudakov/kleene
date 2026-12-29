---
title: Your browser
description: "Let kleene use your own Chrome or Firefox: install the extension, and what it can do there."
---

# Your browser

kleene can use **your own Chrome** (or Firefox), with your sign-ins: open your app, click through it, type, read the page and
take screenshots. It works only in its own cyan **kleene** tab group; your other tabs are never read or touched.
For full-stack work this closes the loop: change the code, run the tests, open the page, and check what you would
check.

![kleene opens the cart in Chrome, presses Checkout and sees a wrong total, fixes the code, reloads, and checks the total again](../assets/demo-browser.gif)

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
updated, it writes the extension anew the first time it uses the browser, and the extension loads itself again:
nothing for you to do. (An extension from before kleene 1.0.49 cannot yet: press ↻ on its card once.) Edge, Brave, Arc and other
Chromium browsers load it the same way.

The extension's id is `jabbdhnnjliklkdnbkiedhmdfpjhgpjd`.

### Firefox

```sh
kleene browser install firefox
```

This writes the extension to `~/.config/kleene/extension-firefox`. In Firefox (139 or later) open
`about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on** and choose `manifest.json` in that folder.
Firefox keeps an unsigned add-on only until it is closed: load it again after a restart. (Firefox Developer Edition
and Nightly keep one with `xpinstall.signatures.required` off.)

## What it can do

The browser is built in and deferred: its tools are loaded only when a task needs them. They are named
`browser__<tool>`:

| Tool | What it does |
| --- | --- |
| `tabs`, `open`, `navigate`, `close` | The tabs of its group: list, open, go to a URL, close |
| `read`, `find` | The page as text; elements by what they say |
| `click`, `hover`, `type`, `press`, `scroll` | Act on the page: an element or a point, a key or a chord (`cmd+a`) |
| `console`, `network` | What the page logged and threw, and its requests: all, or the errors and the failed alone |
| `screenshot` | What the page looks like, for the model to see; the tab stays behind yours |
| `wait`, `javascript` | Wait for something; run a script in the page (a promise is waited for) |

Reading tools run without asking. The others follow your mode: auto runs them, manual asks first.

## How it connects

From the start of a conversation kleene listens on the first free port from 18760 to 18769 on 127.0.0.1, and the
extension connects to each kleene there; the model is offered the browser's tools once a task needs them. Several kleene at once each get the browser, each in a tab group of its own: one never
sees or closes another's tabs.

Only your kleene may use your browser, and it listens only to its own extension. `kleene browser install` makes a
secret (`~/.config/kleene/browser-token`, yours alone to read) and writes it beside the extension; each side proves
to the other that it has it before anything is asked or done, and the secret itself is never sent. A program that
only listens on one of those ports is not obeyed, and no web page can connect at all. An extension that was not
written by `kleene browser install` has no secret and connects to nothing.

In Chrome, clicks, keys and typing are the browser's own input, as yours are, through its debugging protocol: a
page cannot tell them from a person's. While kleene works in a tab Chrome shows its bar, "kleene started debugging
this browser"; it goes when kleene is done. The console and the requests are kept from the moment kleene opens a
tab, the last 500 of each. A dialog a page opens (alert, confirm) is answered with OK, and kleene is told what it
asked.

Firefox gives an extension no such protocol: there clicks and typing are the page's events made by the extension
(a page that trusts only real input may ignore them), a screenshot brings the tab to the front, and `console`,
`network` and `hover` are not to be had.

`KLEENE_NO_BROWSER=1` turns the browser off.

## Several Chrome profiles

An extension belongs to one Chrome profile. Load kleene's in each profile you want it in, click its icon there and give
the profile a name: `work`, `personal`. kleene is connected to all of them at once, and you say which to work in:
"open the board in my work profile".

- With one profile connected no name is needed. With several, kleene works only in one that is named, as each is signed
  in as someone else.
- `"browser_profile": "work"` in your settings (or `KLEENE_BROWSER_PROFILE`) is the one used when none is named.

## Searching the web

Once you ran `kleene browser install`, the agent's `web_search` goes through your Chrome: it opens DuckDuckGo (Google,
when that gives no results) in a tab behind yours, reads the results as soon as they are on the page and closes it. No
key is needed. A page found twice is listed once, and the parameters that only track a visit (`utm_…`, `gclid`,
`fbclid`…) are taken out of the addresses. What to know of it:

- The search is made as you: it is in the browser's history, and an engine may ask whether a person is searching. Then
  that engine is skipped for 5 minutes (answer its question in Chrome meanwhile), and the search says so. A page that
  asks you to accept the engine's cookies is said too: accept them once in Chrome.
- A word that begins with `!` is searched for as it is, not taken by DuckDuckGo for a jump to another site.
- With several profiles it is made in `browser_profile`, else in the first by name.
- `"search": "off"` in your settings turns it off.

### Without Chrome

Where `kleene browser install` was not run, or `KLEENE_NO_BROWSER=1` turns the browser off (a server, `kleene run`
in CI), `web_search` is made by the program of the agent's model, with that program's own web search: Claude Code
(`claude`), Codex (`codex`) or Cursor's agent (`cursor`). Each search is one more run of the program, under the same
sign-in and with the same model, with its web search alone turned on and none of your settings of it (as when it
answers as a model); it answers with the titles, addresses and snippets, listed as the search in Chrome lists them.
What to know of it:

- It takes 10 to 30 seconds, and is counted by the program as any use of it. The snippets are written by its model
  from what the search gave.
- A model of an endpoint (`base_url`) has no such program: without Chrome its agent has no `web_search`.
- `"search": "model"` chooses it where Chrome is there too; `"search": "chrome"` is Chrome alone.
