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
[workflow](../guides/workflows.md) for it; a request no workflow is for is done in
[plain mode](../guides/workflows.md#no-workflow-fits-plain).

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

| Control | Action |
| --- | --- |
| `/help`, `?` | Commands and shortcuts |
| Shift+Tab | Change permission mode |
| Ctrl+R | Show latest reasoning; toggle expanded reasoning |
| Ctrl+P | Expand a collapsed paste for editing |
| Escape | Dismiss completion or interrupt the run |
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
