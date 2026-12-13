---
title: Quick start
description: Run kleene in a project: the terminal, headless commands, and what a first request does.
---

# Quick start

Start it in a project's folder and say what you want:

```sh
cd /path/to/your/project
kleene
```

Changes and commands in the project go ahead without asking (`--ask`, `"mode": "ask"` in the settings or
`KLEENE_MODE=ask` to be asked first). A message is read by the model, which chooses a
[workflow](../guides/workflows.md) for it; a request no workflow is for is done by
[the general agent](../guides/workflows.md#no-workflow-fits-agent).

## Commands

```sh
kleene                                       # interactive, current project
kleene --root /path/to/project review         # uncommitted changes, else branch diff
kleene fix --check 'cargo test -q' 'Fix the tax calculation'
kleene run 'Explain how authentication works' # automatic workflow selection
kleene implement --check 'cargo test -q' 'Add a --verbose flag'
kleene run --flow review --json 'Review these changes'
kleene run 'Explain the pricing code' --then 'Now fix the rounding there'  # one session, two turns
kleene spike 'Find why import loses board settings'
kleene git 'Commit the requested changes'
kleene service 'Get recent error logs for the staging API'
kleene --help
```

Ordinary messages use `auto`. The model selects from a closed workflow schema;
Kleene validates the choice before execution. This is not keyword routing.
Explicit `/review`, `kleene review`, and `--flow` bypass selection. Questions
about a previous result are answered from conversation without tools.

## Terminal controls

The keys are Claude Code's.

| Control | Action |
| --- | --- |
| `/help`, `?` | Commands and shortcuts |
| Enter while it works | The message goes to the run in progress, read at its next step; a slash command waits its turn |
| Shift+Tab | Change permission mode |
| Escape | Dismiss completion or interrupt the run |
| Escape Escape | With text, clear it (↑ brings it back); on an empty prompt, rewind |
| ↑ ↓, Ctrl+P Ctrl+N | History (Ctrl+P first opens a collapsed paste) |
| Ctrl+R | Search the history for the text typed; again for older |
| Ctrl+O | Show latest reasoning; toggle expanded reasoning |
| Ctrl+B | Send the running turn to the background |
| Ctrl+S | Stash the prompt; on an empty prompt, bring it back |
| Ctrl+G | Edit the prompt in `$VISUAL` / `$EDITOR` |
| Ctrl+K, Ctrl+U, Ctrl+W, Alt+D / Ctrl+Y | Cut to line end, line start, previous space, word end / paste back |
| Alt+B, Alt+F, Ctrl+A, Ctrl+E | Word back, word forward, line start, line end |
| Ctrl+_ | Undo the last edit |
| Ctrl+L | Redraw the screen |
| Ctrl+Z | Suspend (Unix); `fg` resumes |
| Alt+P | Switch model |
| Ctrl+C, Ctrl+D | Clear, interrupt or exit; Ctrl+D with text deletes forward |
| `/resume`, `/rewind` | Resume a session or inspect previous turns |
| `/effort max` | Set default effort; flow stages may override it |
| `/model` | List models and check connectivity |
| `/voice` | Turn the voice on or off |

## What a change must not leave behind

Before a change is checked, the lines it added are looked over for what a
pre-commit hook refuses: a private key or a token, a debugger's stop
(`breakpoint()`, `debugger;`, `dbg!`), an unresolved merge mark, a line
crediting an AI. What is found goes back to the model, twice at most, and is
shown to you either way.
