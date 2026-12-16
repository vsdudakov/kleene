---
title: Quick start
description: "Run kleene in a project: the terminal, headless commands, and what a first request does."
---

# Quick start

Start it in a project's folder and say what you want:

```sh
cd /path/to/your/project
kleene
```

kleene starts in auto mode: changes and commands go ahead, and a push, a post or what cannot be undone asks
first. Shift+Tab changes the [mode](../guides/using.md#permission-modes), as in Claude Code
(`--permission-mode manual` starts in another). A
message goes to one agent, which reads, edits and runs commands with kleene's tools until the work is done, and
may start agents in the background for parts that do not depend on each other.

## Commands

```sh
kleene                                       # interactive, current project
kleene --root /path/to/project               # another project
kleene -c                                    # continue the most recent conversation
kleene -r                                    # pick a kept conversation from a list
kleene -r <id>                               # continue that one; leaving kleene says its id
kleene run 'Explain how authentication works' # headless: one turn, then exit
kleene run --json 'Review the uncommitted changes'  # every event as a JSON line
kleene run 'Explain the pricing code' --then 'Now fix the rounding there'  # one session, two turns
kleene --help
```

`/fix` and `/review` are messages to the agent in so many words; a review,
a fix, a commit or a question are all asked for in plain words, in the terminal
or with `kleene run`. Your own commands, skills, agents and flows are files in
`.kleene/commands/`, `.kleene/skills/`, `.kleene/agents/` and `.kleene/flows/`; Claude Code's `.claude/skills/`
and `.claude/agents/` are read as they are ([Using kleene](../guides/using.md#skills)).

On the first start in a folder kleene asks whether you trust it: it will read its files and use what the project
sets up (its settings, hooks, MCP servers, commands). `kleene run` does not ask, and says so. With no model named
anywhere, it then asks which model to work with ([Installation](installation.md#setting-it-up)).

## Terminal controls

The keys are Claude Code's.

| Control | Action |
| --- | --- |
| `/help`, `?` | Commands and shortcuts |
| Enter while it works | The message goes to the run in progress, read at its next step; a slash command waits its turn |
| Shift+Tab, `/plan [task]` | Change permission mode; plan mode at once |
| Escape | Dismiss completion, or stop the run or the `!` command; a message that still waited is back in the input |
| Escape Escape | With text, clear it (↑ brings it back); on an empty prompt, rewind |
| ↑ ↓, Ctrl+P Ctrl+N | History (Ctrl+P first opens a collapsed paste) |
| Ctrl+R | Search the history for the text typed; again for older |
| Ctrl+O | Show latest reasoning; toggle expanded reasoning |
| Ctrl+B | Send the running command, or the agent waited for, to the background (twice in tmux) |
| Ctrl+X Ctrl+S, Ctrl+Enter | Send a waiting message now |
| ↑ on an empty input | Take back a waiting message, to change it and send it again |
| Ctrl+S | Stash the prompt; on an empty prompt, bring it back |
| Ctrl+G | Edit the prompt in `$VISUAL` / `$EDITOR` |
| Ctrl+K, Ctrl+U, Ctrl+W, Alt+D / Ctrl+Y | Cut to line end, line start, previous space, word end / paste back |
| Alt+B, Alt+F, Ctrl+A, Ctrl+E | Word back, word forward, line start, line end |
| Ctrl+_ | Undo the last edit |
| Ctrl+V | Paste the clipboard: its picture as `[Image #1]` in the message, else its text (Alt+V on Windows); a picture's file dropped on the terminal does the same |
| A click on the text you type | Put the cursor there; a drag or a double click selects (beside it the wheel and selecting stay the terminal's) |
| Ctrl+C, Ctrl+X, or a right click, with a selection | Copy it, cut it, copy it; typing or pasting replaces it |
| Right click on the text you type | Paste, as Ctrl+V does (with nothing selected) |
| Ctrl+T | Switch the word before the cursor to the other keyboard layout: `ghbdtn` → «привет», `сщььше` → "commit", again → back (`"layout_switch": true` does it as you type) |
| Ctrl+L | Redraw the screen |
| Ctrl+Z | Suspend (Unix); `fg` resumes |
| Alt+P | Choose the model |
| Ctrl+C, Ctrl+D | Ctrl+C interrupts what runs; with nothing running it clears the text (↑ brings it back), then exits. Ctrl+D with text deletes forward |
| `/resume`, `/rewind [n] [code\|chat]` | Resume a session, or go back to before a turn (its files, the conversation, or both) |
| `/bg <task>`, `/agents` | Start an agent in the background; list the agents |
| `@<agent> <task>` | Give the work to an agent of yours (`@` offers them, then files) |
| `/<skill> [args]`, `/<command> [args]` | Run a skill or a command of yours |
| `/flow`, `/flow <name> <input>` | List your flows; run one (`/<name> <input>` too) |
| `/layout-switch [on\|off]` | Fix words typed in the wrong keyboard layout as you type (off unless turned on) |
| `/memory`, `/remember [--me] <text>` | Show the memory; keep a line for this project (`--me`: for you, in every project) |
| `/permissions` | Show the saved allow and deny rules |
| `/effort max` | Set the effort, for the agent and every agent it starts |
| `/model`, `/model <name>` | Choose the model on a card (Claude, Codex, OpenAI API), or switch by its name |
| `/voice [human\|system\|off]` | Choose who speaks, or turn the voice off |
| `/voice-language [en\|ru]` | The language the voice hears and speaks (English unless chosen), kept for the next start |
| `/voice-words [<word>\|default]` | The word a spoken request begins with; said again with "send", it is sent |
| `/update` | Update kleene, the way it was installed |

A large paste appears as `[Pasted text · N lines]`; the model receives the full text.
