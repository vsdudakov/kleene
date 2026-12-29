---
title: Configuration
description: settings.json, environment variables and where kleene keeps its files.
---

# Configuration

Everything is in one place, `settings.json`: the person's
(`~/.config/kleene/settings.json`), then the project's
(`<project>/.kleene/settings.json`), whose keys win. A flag wins over a
variable, a variable over the files.

```json
{
  "model": "claude:sonnet",
  "tools": {
    "blender": "/Applications/Blender.app/Contents/MacOS/Blender",
    "imagegen": "my-imagegen"
  },
  "permissions": {"allow": ["Shell(cargo test:*)"], "deny": ["Shell(rm:*)"]},
  "hooks": {"after_edit": ["cargo fmt"]},
  "mcp": {
    "tracker": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer $TRACKER_TOKEN"}},
    "logs": {"command": "logs-mcp-server", "args": [], "env": {"LOGS_TOKEN": "$LOGS_TOKEN"}}
  }
}
```

| Key | What it is | Also |
| --- | --- | --- |
| `model` | Who works, the agent and every agent it starts: `claude` or `codex` (the one of its models each request needs, the same as `claude:auto`), `claude:opus`, `codex:<model>`, `claude:default`, or a model of the endpoint | `--model`, `KLEENE_MODEL`, `/model` |
| `fallback` | The models that take over, in order, when `model` is not there: its program or endpoint not reached, the subscription's limit hit, the provider overloaded, its sign-in gone. The next one takes the same call, if no word of it came yet, and keeps working for the rest of the agent's life; you are told at the next turn. `["codex", "cursor:auto"]` | `KLEENE_FALLBACK=codex,cursor:auto` |
| `tools` | Where Blender, Unity and Godot are (`blender`, `unity`, `godot`); a command of yours that generates pictures (`imagegen`), and one that generates 3D models (`modelgen`): for the artist's tools | `KLEENE_BLENDER`, `KLEENE_UNITY`, `KLEENE_GODOT`, `KLEENE_IMAGEGEN`, `KLEENE_MODELGEN` |
| `permissions` | Rules: `allow` and `deny`, such as `Shell(git push:*)` or `Edit(src/**)`. "Don't ask again" writes to the project's file: the command as it is, or its kind (`Shell(git push *)`) | `/permissions` |
| `hooks` | Your commands around the work. `before_tool` runs before a tool call: one that fails blocks the call, and its output says why. `after_edit` runs after kleene's file tools change a file: you and the model are shown what it says. `turn_end` runs after each of your turns that you did not stop. A hook sees `KLEENE_TOOL` (`Shell`, `Update`, …, or `turn_end`), around a call `KLEENE_TITLE` (the call as it is shown), after an edit `KLEENE_FILE`. Around a [flow](using.md#flows-of-your-own): `flow_start`, `step_start` (what it prints is added to the step's task; one that fails refuses the step), `step_end`, `flow_waits` and `flow_end`, which see `KLEENE_FLOW`, `KLEENE_RUN`, `KLEENE_STATE`, `KLEENE_INPUT`, `KLEENE_WORD` and `KLEENE_REPORT` | |
| `mcp` | Servers whose tools the model gets: a program to start, or an address. `"publishes": ["send_message"]` names the server's tools that send something to people (a message, a comment, an email): as a push, no mode lets one run, only your rule that names it (`slack:send_message`) or your yes. A server marks such a tool itself with `_meta: {"kleene/publication": true}` in its `tools/list` | |
| `mode` | The [permission mode](using.md#permission-modes) to start in: `"manual"`, `"acceptEdits"`, `"plan"` or `"auto"` (unset). `"ask"` is `"manual"` | `--permission-mode`, `--ask`, `--auto`, `KLEENE_MODE`, Shift+Tab |
| `max_turns` | For `kleene run` only: the most model calls the work on one message may take, the background agents' too; then the turn stops and the run fails ([limits](using.md#limits)). No limit unless set | `--max-turns`, `KLEENE_MAX_TURNS` |
| `max_budget_usd` | For `kleene run` only: the most dollars the run's model calls may cost, by what they say they cost; then the turn stops and the run fails ([limits](using.md#limits)). No budget unless set | `--max-budget-usd`, `KLEENE_MAX_BUDGET_USD` |
| `models` | A model's profile, by its name (below) | |
| `layout_switch` | `true`: a word typed in the wrong keyboard layout (`ghbdtn`) is turned into the right one («привет») as you finish it, as Punto Switcher does; Ctrl+_ takes it back. Off unless set; Ctrl+T turns a word by hand either way | `/layout-switch [on\|off]`, `KLEENE_LAYOUT_SWITCH=1` |
| `voice_language` | `"ru"`: the [voice](voice.md) hears and speaks Russian. English unless set; never guessed from the speech | `KLEENE_VOICE_LANGUAGE=ru` |
| `search` | Where the agent searches the web: `chrome` ([your own](browser.md#searching-the-web)), `model` (the program of the agent's model, with its own web search: Claude Code, Codex, Cursor's agent; [more](browser.md#without-chrome)) or `off`. Without it: `chrome` once `kleene browser install` was run, else `model` (with `KLEENE_NO_BROWSER=1` too); a model of an endpoint then has no `web_search`. Read from your settings only, never a project's | `KLEENE_SEARCH` |
| `browser_profile` | The Chrome profile kleene works in when several are connected and none is named, by its name in kleene's extension. Read from your settings only, never a project's | `KLEENE_BROWSER_PROFILE` |
| `voice_start` | The word that begins a spoken request; said again with "send", it is sent ([voice](voice.md#your-own-word)). `kleene` («клини») unless set | `KLEENE_VOICE_START` |
| `voice_send`, `voice_cancel` | The word that sends a spoken request, and the one that clears it and ends the listening; a few spellings each, parted by commas. `start` («старт») and `cancel` («отмена») unless set | `KLEENE_VOICE_SEND`, `KLEENE_VOICE_CANCEL` |
| `compact_after_tokens` | Estimated prompt size at which kleene summarizes older messages. Defaults to 60,000, and to 150,000 with Claude Code, Codex or Cursor's agent as the model. Set to 0 to disable conversation summaries | |
| `tool_output` | How much of one tool result the model is shown, in characters: `lines` and `chars` of any result (120 and 8,000 unless set, and 2,000 and 60,000 with Claude Code, Codex or Cursor's agent as the model; more is cut, saying so); `shell_chars` of a command's output, whose beginning and end are shown and the whole kept in a file of kleene's scratch folder that the result names (`chars` unless set, and 30,000 with those agents as the model); `mcp_chars` of an MCP server's tool's answer, cut at it, saying so; without it, cut as any result. `{"shell_chars": 30000, "mcp_chars": 100000}` | |
| `sandbox` | The sandbox of the commands the model runs, as `--sandbox` (`true`), or `{"read": [...], "write": [...], "network": true}`: `write` adds places they may write, `network` lets them reach it, and `read` closes it: they read the system's programs, libraries and `/etc`, where they write and the folders named alone, and of the temp folder only kleene's own; on Linux they see no process but their own ([more](using.md#a-closed-sandbox)). A value of another shape closes it with nothing named. Read from your settings only, never a project's | |
| `update_check` | `false`: kleene does not ask, once a day, whether a newer version is out | `KLEENE_NO_UPDATE_CHECK=1` |

A profile is for what a model's endpoint wants; an agent needs none.
`"vision"` says whether an endpoint's model is sent pictures,
`"structured_output"` whether the endpoint decodes an answer to a JSON schema
(`response_format`), and `"temperature"`, `"top_p"`, `"max_tokens"` are sent as
they are named.

| Setting | Location or value |
| --- | --- |
| Endpoint | `KLEENE_BASE_URL` |
| Model | `KLEENE_MODEL` |
| kleene's own folder | `~/.config/kleene`, or the one `KLEENE_CONFIG_DIR` names |
| User settings | `~/.config/kleene/settings.json` |
| Project settings | `<project>/.kleene/settings.json` |
| Extra settings file | `KLEENE_SETTINGS`, read after the user's and before the project's |
| Your commands | `<project>/.kleene/commands/<name>.md`, then `~/.config/kleene/commands/` |
| Skills | `<project>/.kleene/skills/<name>/SKILL.md`, then `.claude/skills/`, `~/.config/kleene/skills/`, `~/.claude/skills/` |
| Agents of your own | `<project>/.kleene/agents/<name>.md`, then `.claude/agents/`, `~/.config/kleene/agents/`, `~/.claude/agents/` |
| Flows | `<project>/.kleene/flows/<name>.toml`, then `~/.config/kleene/flows/` |
| Folders you trust | `~/.config/kleene/trusted.json` |
| Who is signed in to Cursor | `~/.config/kleene/cursor-agent.json`: what Cursor's agent wrote of your sign-in, given to its next run so it starts 2.5 s sooner; nothing else of its settings |
| Memory | `~/.kleene/memory/` (yours), `~/.kleene/projects/<project>/memory/` (the project's) |
| Project state | `~/.kleene/projects/<project>/`: sessions, flow runs, memory. `<project>/.kleene/`: worktrees, pictures shown to the model, the artist's tools' kept versions of files |
| kleene's own MCP servers | on unless `KLEENE_NO_ART=1`, `KLEENE_NO_BROWSER=1` |
| Model profile | `{"models": {"<model>": {"temperature": 0.7, "structured_output": true}}}` in a settings file |

Add kleene's state to your project's `.gitignore`, and keep what you share in Git:

```gitignore
.kleene/*
!.kleene/settings.json
!.kleene/commands/
!.kleene/skills/
!.kleene/agents/
!.kleene/flows/
```

A home folder (`~/.config/kleene`, `~/.claude`) is read only by a kleene without its own `KLEENE_CONFIG_DIR`. Requests and relevant repository
context go to the endpoint you configure. `SLM_BASE_URL` and `SLM_MODEL` remain
fallback names when the new variables are unset.

A command of your own is a Markdown file: its text is sent as a message, with
`$ARGUMENTS` replaced by what follows the command's name. An optional header
says what it is:

```markdown
---
description: Explain a file to a newcomer
---
Explain $ARGUMENTS as you would to someone new to the project.
```

The effort is `auto` by default. With a model of an endpoint it is `low`, and
`medium` for the turn's first step and for the step after a call that failed (a
command, a check, an edit). Claude and Codex keep one effort for a turn:
`medium`, or with `claude:auto` and `codex:auto` the one the request needs
([Models](models.md#claude-code-and-codex)). The
names `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, and `max` are passed
directly as `reasoning_effort`, the same for the agent and every agent it starts
(`--effort`, `/effort`). Model-server support
varies; kleene does not silently replace a rejected level.

## Execution limits

A turn has no limit of steps, of tokens or of time: it goes on until the agent
answers or you stop it. A run with nobody at it can be given a limit of model
calls and a budget: `kleene run --max-turns`, `--max-budget-usd`
([limits](using.md#limits)). `--context-tokens` (120,000 unless set; 200,000 with Claude Code, Codex or Cursor's agent as the model) is the model's
context per request. A shell command stops after its timeout (120 seconds unless
the agent asks for more, at most 600); one sent to the background, by you
(Ctrl+B) or by the agent itself for a server, a watcher or a long build, has none.
One tool result shows the model what `tool_output` allows (above). At
`compact_after_tokens` or 80% of the prompt budget, whichever is lower,
kleene asks the selected model for one summary of the older conversation.
It aims to keep roughly a quarter of the threshold in the prompt, including
recent messages and the current request. The saved conversation includes its
full message history and the summary, which is reused when you resume the session.
The summary call counts toward the run's model calls and reported cost.
If the prompt still exceeds 80% of its budget, older tool results may be replaced
with a one-line notice in that request. When starting Codex, Claude Code or Cursor, kleene
also checks the formatted transcript against the estimated remaining prompt budget.
Codex accepts at most 1,048,576 characters of input. If needed, kleene omits older
messages from this request, keeping the latest user message and the latest call
with its results. If those alone cannot fit, kleene reports the limit without retrying.
A running agent manages its own accumulated context.
