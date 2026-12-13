---
title: Configuration
description: settings.json, environment variables and where kleene keeps its files.
---

# Configuration

Everything about models is in one place, `settings.json`: the person's
(`~/.config/kleene/settings.json`), then the project's
(`<project>/.kleene/settings.json`), whose keys win. A flag wins over a
variable, a variable over the files.

```json
{
  "model": "claude:sonnet",
  "reviewer": "codex",
  "flows": {
    "texture": "claude:sonnet",
    "model3d": "claude:opus",
    "review": "codex"
  },
  "tools": {
    "blender": "/Applications/Blender.app/Contents/MacOS/Blender",
    "imagegen": "my-imagegen"
  },
  "mcp": {
    "tracker": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer $TRACKER_TOKEN"}},
    "logs": {"command": "logs-mcp-server", "args": [], "env": {"LOGS_TOKEN": "$LOGS_TOKEN"}}
  }
}
```

| Key | What it is | Also |
| --- | --- | --- |
| `model` | Who works: `claude`, `claude:opus`, `codex`, `codex:<model>`, or a model of the endpoint | `--model`, `KLEENE_MODEL`, `/model` |
| `reviewer` | Who reviews a finished change in place of the model that made it; unset, the same model | `--reviewer`, `KLEENE_REVIEWER` |
| `flows` | Another model for one workflow, by its name | |
| `tools` | Where Blender and Unity are (`blender`, `unity`); a command of yours that generates pictures (`imagegen`) | `KLEENE_BLENDER`, `KLEENE_UNITY`, `KLEENE_IMAGEGEN` |
| `mcp` | Servers whose tools the model gets: a program to start, or an address | |
| `mode` | `"ask"`: ask before every change and every command. Unset, they go ahead | `--ask`, `KLEENE_MODE` |
| `models` | A model's profile, by its name (below) | |

A profile is for what a model's endpoint wants; an agent needs none.
`"plans"` says whether `implement` begins with a planning stage of its own
(off for `claude` and `codex`, which plan as they work; on for an endpoint's
model), and `"vision"` whether an endpoint's model is sent pictures.

| Setting | Location or value |
| --- | --- |
| Endpoint | `KLEENE_BASE_URL` |
| Model | `KLEENE_MODEL` |
| User settings | `~/.config/kleene/settings.json` |
| Project settings | `<project>/.kleene/settings.json` |
| Workflows | `<project>/.kleene/flows/`, then `~/.config/kleene/flows/` (`kleene flows reset` writes the templates there), then the ones kleene carries |
| Project state | `<project>/.kleene/`: logs, sessions, memory, snapshots |
| Extra settings file | `KLEENE_SETTINGS`, read after the user's and before the project's |
| Model profile | `{"models": {"<model>": {"temperature": 0.7, "structured_output": true}}}` in a settings file |

Add `.kleene/` to your project's `.gitignore`. Requests and relevant repository
context go to the endpoint you configure. `SLM_BASE_URL` and `SLM_MODEL` remain
fallback names when the new variables are unset.

The effort names `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, and `max`
are passed directly as `reasoning_effort`. Model-server support varies; Kleene
does not silently replace a rejected level.

| Stage | Default effort |
| --- | --- |
| Workflow selection, conversational answer | `none` |
| Work plan | `medium` |
| Execution of a work plan | `none` |
| Diagnosis after a failed work check/action | `high` |
| Review analysis | `max`; bounded parallel parts use `low` |
| Verification of review findings | `low` with reasoning allowed; schema repair uses `none` |
| Initial fix attempt | `low`; failed check escalates to `high` |

Answers the engine reads as data (an implementation plan, a review's file
list, a change task's scope and check) are decoded to a JSON schema through
`response_format` when the step has no tools, and asked for once more in the
schema when a tool-using step answered in words the engine cannot read. Set
`structured_output` to `false` in the model's profile for a server without
schema decoding. The schema fixes an answer's form, not whether it is right.

Effort and output-token limits are separate. Truncated or empty answers cannot
complete a task. One recovery attempt may request a concise draft; a review
draft must still pass the report stage before becoming visible.



## Execution limits



There is no aggregate token-spending ceiling or whole-task/agent wall-clock
deadline. Context size and each response limit still respect the model window.
`--max-model-calls` (128 by default) bounds runaway work. `--tool-timeout` (120
seconds) bounds individual shell/MCP calls; `--check-timeout` (900 seconds) bounds
individual checks. All three accept positive values.

Repeated source ranges at the same revision do not count as progress. Discovery
hands off to review when it stops finding files, rather than repeatedly reading
the implementation. A timed-out mutation has unknown effect and must be
reconciled by reading service state before another write.
