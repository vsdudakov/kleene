# Changelog

What changed for someone who uses kleene. Versions follow [semantic versioning](https://semver.org/).

## 1.0.0

The first release: a coding agent in your terminal that also uses your browser.

### Install

- **macOS and Linux**: `brew install vsdudakov/tap/kleene`.
- **Ubuntu, Debian** (Ubuntu 20.04, Debian 12 and later): kleene's apt repository. **RHEL, Rocky, Alma** (8 and later) and
  **Fedora**: its dnf repository. Both at [vsdudakov.github.io/packages](https://vsdudakov.github.io/packages/),
  signed.
- **Windows**: `scoop bucket add kleene https://github.com/vsdudakov/scoop-bucket` then `scoop install kleene`, or
  the `.msi`.
- Each release also has the `.tar.gz`, `.deb`, `.rpm`, `.msi` and `.zip` downloads and the Chrome extension
  (`kleene-extension-<version>.zip`), each with its SHA-256.

### What it does

- **One agent**, as Claude Code and Codex are: `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list, and
  agents of its own in the background (four at once, `/bg`, Ctrl+B).
- **Any model**: `/model` (Alt+P) chooses on a card: Claude (Claude Code, then Opus, Sonnet or Haiku), Codex, or
  OpenAI API (an endpoint, OpenAI's or any compatible server's, its API key, and a model from its list). The first
  start asks; the choice is kept, the key in `~/.config/kleene/keys.json`, readable by you alone and sent only to
  its endpoint.
- **Your browser**: your own Chrome, with your sign-ins, in kleene's tab group: open, read, click, type,
  screenshots. `kleene browser install` writes the extension out and says how to load it.
- **Skills, agents, flows and commands of your own**, as files in `.kleene/` (Claude Code's `.claude/` skills and
  subagents work as written). A flow is a state machine of agents: `/flow <name> <input>`.
- **An artist's tools**: Blender, run and measured (models, textures, bakes, renders), pictures, and Unity projects.
- **Voice**: talk instead of typing and hear the answer, in a voice of your own, all on your computer.
- **Your rules**: `allow` and `deny` rules, hooks, and the mode (ask, auto, plan, accept edits); a push or a post
  is asked about unless a rule allows it. A folder is used once you trust it, asked on a card at its first start.
- **What it keeps**: conversations (`/resume`), each turn's files (`/rewind`, Esc Esc), a memory per project and one
  of yours (`/remember`).
- **Updates**: the version is in the header; at the start, at most once a day, kleene says when a newer one is
  out, and `/update` installs it the way kleene was installed (Homebrew, apt, dnf, Scoop or cargo).
  `"update_check": false` or `KLEENE_NO_UPDATE_CHECK=1` turns the check off.
- **Headless**: `kleene run` for one request with nobody at the screen, `--json` for every event as a line.
- **MCP**: your servers, beside kleene's own.
- **A Rust library**: the agent core, `kleene-core`, with models and frontends of your own.
