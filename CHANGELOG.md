# Changelog

What changed for someone who uses kleene. Versions follow [semantic versioning](https://semver.org/);
before 1.0 a minor version may change behaviour.

## Unreleased

### Added

- **Choosing the model is a card**: `/model` (Alt+P) offers Claude, Codex and OpenAI API. Claude asks which of its
  models; OpenAI API asks the endpoint (OpenAI's own is offered, or any compatible server) and the API key, then
  lists the endpoint's models to pick from, typed to filter. The first start, with no model named, asks the same.
  The choice is kept for the next start (`model`, `base_url` in `~/.config/kleene/settings.json`); a key is kept in
  `~/.config/kleene/keys.json`, readable by you alone, and sent only to the endpoint it was given for.
- **API keys**: an endpoint's key is sent as `Authorization: Bearer` (`KLEENE_API_KEY` for `KLEENE_BASE_URL`'s
  endpoint, the kept key, or `OPENAI_API_KEY` at OpenAI's). At OpenAI's API the reply limit is sent as
  `max_completion_tokens`, a reasoning model gets no sampling and any other model no effort.
- **The Chrome extension in each release** as `kleene-extension-<version>.zip`, to unpack and load.

### Changed

- **The folder question is a card**, with the logo: the folder, what trusting it means, Yes or No by ↑↓ and ⏎
  (or y, n, Esc).
- **`kleene browser install` writes the extension out** (to `~/.config/kleene/extension`, at kleene's version) and
  says the three steps to load it in Chrome: it carries the extension, so an installed kleene has it on every system.

### Fixed

- **Windows**: kleene's folder (settings, keys, trusted folders, memory) was taken relative to wherever kleene
  started, Windows setting no `HOME`; it is `%USERPROFILE%\.config\kleene` now. `claude` and `codex` installed by
  npm (`.cmd`) are found.

## 0.2.1

### Changed

- **Each system's own way to install.** macOS: a disk image with **Kleene.app** to drag to Applications (opening it
  opens Terminal with `kleene` on the PATH), with an icon. Windows: an `.msi` that puts kleene in Program Files and
  on the PATH, and a `.zip`. Linux: a `.deb` (`sudo apt install ./kleene_<version>_<arch>.deb`) and a `.tar.gz`.
  The release workflow builds and packs without publishing with `dry_run`.

## 0.2.0

### Added

- **Skills**, as Claude Code's: `<name>/SKILL.md` in `.kleene/skills/`, `.claude/skills/`, `~/.config/kleene/skills/`
  or `~/.claude/skills/`. The agent reads one with its `skill` tool when the work is one it is for; you type
  `/<name>`. `$ARGUMENTS`, `$N`, `${CLAUDE_SKILL_DIR}`, `disable-model-invocation`, `user-invocable`.
- **Agents of your own**, as Claude Code's subagents: `<name>.md` in `.kleene/agents/` or `.claude/agents/` (and
  your own folders), with `description`, `tools`, `disallowedTools`, `model`, `effort` and `skills`. As in Claude
  Code, the agent gives work to one when the work is one it is for, and always to one you name: `@<name> <task>`
  (offered after `@`).
- **Flows of your own**: `.kleene/flows/<name>.toml`, a state machine whose states each give a task to an agent,
  moving on by `next` or by the word the agent's report ends with. Only you run one: `/flow` lists them,
  `/flow <name> <input>` (or `/<name> <input>`, or `kleene run "/flow …"`) runs one (ADR 0016).
- **A folder you trust**: the first start in a folder asks whether you trust its files; a yes is kept for the
  repository. Outside a Git repository kleene says that a change made through the shell has no history.
- A Git worktree the agent makes goes in `.kleene/worktrees/<name>`, on a branch `worktree-<name>`.

### Removed

- **The brief and the picture tools of `kleene art mcp`.** `asset_brief`, `asset_check`, `image_info`,
  `image_tile`, `image_compare`, `image_edit` and `image_atlas` are gone: on the bench the work came out as well
  without them (19/32 against 20/32 on `art`, −3 pp, 95% interval −12…+6) for a third fewer tokens. The agent
  measures and looks at what it made itself, and changes pictures with a script of its own; the guides say how.
- **The workflows.** `kleene-flows`, `kleene flows list|reset|mcp`, the `flows` folders, and the commands
  `/spike`, `/implement`, `/git`, `/service`, `/run`, `/model3d`, `/texture`, `/picture`, `/optimize`, `/bake`,
  `/render`, `/unity` are gone. On the bench they did not help: 85/98 with them, 86/98 without (49 tasks × 2,
  −1 pp, 95% interval −7…+5), and the agent called one in 6 runs of 52 (ADR 0014). What the review workflow knew
  is now the agent's: "the changes" with none is answered as nothing to review. A command of your own no longer
  has a `flow:` line.
- **The bench's gates and reports.** `kleene-bench` is `run`, `pair` and `validate`, on the suites `smoke`, `dev`
  and `art` (ADR 0015); `protect`, `verdict`, `gate`, `pipeline-gate`, `compare`, `report` and `paired`, the
  protected set, `bench/run.py` and the twenty older suites are gone.

### Fixed

- `agent_result` with the agent's number written as a string (`"1"`) took it as agent 0: the report of a background
  agent was never taken, and the model asked again and again.
- On the bench, a run of any agent that the model endpoint went away under is started again and, if lost every
  time, not measured; before, only kleene's runs were, and OpenCode's were graded as its failures. Each run builds
  into a Cargo target of its own (the `hard` tasks shared one).
- `art__unity_check` says a reference Unity would read as nothing (`fileID: 0`, or not the asset's own object, as
  a texture named `{fileID: 0, guid, type: 2}`) and the reference it should be.

### Changed

- **An artist's work is the agent's, with the artist's tools** served by `kleene art mcp` (`art__…`; the
  crate `kleene-art`): the guide for the kind of work, then the work, measured with Blender and the files. `KLEENE_NO_ART=1` leaves the tools out.
- `/fix` and `/review` are requests to the agent in so many words.
- A cherry-pick to release branches and moved tags are finished on the remote; `gh pr comment` that your rules
  allow goes ahead after another way to post found nobody to ask; files are read, edited and written with
  kleene's own tools, which `/rewind` can put back.

## 0.1.0

### Added

- **Work is done by the general agent, as in Claude Code and Codex.** Whatever kleene chooses for a request
  goes to its general loop with every tool from the start (git operations and a workflow you name with
  `--flow` keep their own run). Reviews, self-reviews and artist operations are the agent's `workflow` tool:
  it runs the workflow made for the job, reads its result and finishes what it left. Missing access is asked
  for, never searched for; a message you add while it works is answered in your language.
- **A workflow cannot stop the work.** A workflow that stops for a reason of kleene's own — a contract, a
  stage, a tool, a failed choice of workflow — hands the request, once, to kleene's general loop with every
  tool, the same model and the same permissions, with what was changed kept. Your "no", your rules, your
  stop and another project are never carried on. Done is taken on evidence: the checks are run again on the
  final files and what the self-review found is re-reviewed; no model is asked whether the request is met
  (ADR 0010).
- **The general agent takes fewer steps**: `read` reads several files in one call (`also`), the agent is told
  to find its way with one shell command or the index and to send independent calls together, and keeps a task
  list only for long work. It is told the recent conversation on every request, reads a pull request with `gh`,
  and a pull request asked for in words is opened from its change. A workflow it runs that did its job is not
  done again.
- **`choose_by_model`** (on by default; `"choose_by_model": false` or `KLEENE_CHOOSE_BY_MODEL=0` turns it off):
  off, a request with nothing for the chooser to decide goes straight to the general agent, about 7 s sooner
  with a CLI model; the chooser's word on the request is what weaker models need (gpt-6-luna: 15/16 with it,
  11/16 without).
- **A permission rule judges a compound command part by part**, as Claude Code does: `Shell(git push:*)`
  allows `git commit -m x && git push`, and no longer `git push && gh pr comment …`. A push a rule allows but
  written with `$(…)` is refused with a word to run it plainly.
- **A pull request's review goes to a connector only when it is GitHub's**; with a browser alone connected it
  fetches the diff with `gh`.
- **The bench lets kleene push and post what a task asks for**, as Claude Code and Codex are let do it there
  (`publish=ask` keeps the refusal).
- **A push, a comment or a pull request already on the remote is not done again**, whatever command repeats
  it; one whose answer was lost is found done.
- **A review of named code says its coverage**: "reviewed N of the M files the request names", and which not.
- **Codex's and Claude Code's tokens are counted** when the agent ends before it says them (as kleene ends it
  at a tool call): estimated from what was sent, plus what the agent adds of its own, and marked so. The
  bench's `codex` agent reads Codex's own count from `exec --json`.

- **Workflows are files of yours.** The workflows kleene carries are templates, written out at the first
  start to `~/.config/kleene/flows/` by category (`general`, `developer`, `artist`, `services`). One
  changed, removed or added there is what there is; `description` says when it is chosen. `kleene flows`
  lists them, `kleene flows reset` puts the templates back.
- **Plain mode.** A request no workflow is for goes to the model as it was asked: `claude -p` or
  `codex exec` working on their own in the project, or one request to an endpoint's model, with no prompt
  or tool of kleene's. `/plain` and `kleene run --flow plain` ask for it by name.
- **A voice of your own.** BlueTTS (Russian and English) run on your computer; `voice.json` (the voice)
  and `speech.toml` (stress, compounds, respellings) are files in `~/.config/kleene/`.
  `kleene voice say` says a text into a sound file, `kleene voice reset` restores the templates.
- **Claude Code and Codex as the model** (`--model claude`, `--model codex`).
- **An artist's workflows**: `model3d`, `optimize`, `bake`, `render`, `texture`, `picture`, `unity`,
  each measured by the harness against a brief.
- **The voice** on macOS, Linux and Windows: start it and talk, with nothing to say first. Talk in the room is kept
  out by its loudness, and speech that asks for nothing is marked an aside and ignored (`general/aside.toml`).
- **MCP clients** in `settings.json`, over stdio and HTTP.
- **An artist's bench suite** (`bench/suites/artist.toml`), its sources made and results measured by Blender.
- **Releases**: a disk image for macOS (Apple silicon), `kleene.exe` for Windows, a binary for Linux (x86-64, arm64).
- This documentation site.

### Fixed

- A request to review a pull request and post the result posts it: the finished report becomes a comment on the
  pull request (`gh pr comment`), after the permission gate. The review ran, posted nothing and ended `done`.
  Now a review that was to be posted and was not ends `stuck` and says why. "Post it" after a review posts the
  report already given, without reviewing again.
- kleene can use your Chrome: `kleene browser install`, then load `extension/` unpacked. Its tools (tabs,
  open, navigate, read, find, click, type, press, scroll, screenshot, wait, javascript, close) work in kleene's
  own tab group only, and only the extension can connect to them (ADR 0009).
- `gh api` that only reads (no method but GET, no fields) is no longer refused as a post: reading a pull
  request's comments was.
- A change to a pull request the request names is pushed to that pull request's branch, and a comment saying
  what was done is posted when the request asks for one ("fix all copilot comments <PR> and post a comment").
- A change asked for "in one PR" ("create a PR", "open a pull request") is, once done, committed (on a branch
  of its own when kleene is on the default one), pushed and opened with `gh pr create`; the push and the pull
  request are asked about as a post is, and a change that was to be opened and was not ends stuck.
- The workflow chooser reads an agent's own wording of its answer (`"workflow"` for `"flow"`, a field of its
  own, an intent its workflow does not have) instead of failing the request: Codex's did, every few requests.
- A review of a pull request that is not checked out kept nothing: its validator was not told the diff is the
  source. A review stopped by the person no longer lists every file as an incomplete review, and a failure
  says "subprocess:" no more than once.
- `bench/suites/usage.toml`: sixteen requests as the author types them (review and post, Rollbar issues in one
  PR and resolving them, a pasted CI log, "да, исправь", "закоммить", cherry-picks to two releases with their
  tags moved, main merged into a PR with a conflict, Copilot's comments fixed and answered, a Trello card and a
  Jira issue implemented as a PR, "закоммить, запушь и задеплой"), every one `auto`, with stand-ins for `gh`,
  Rollbar, Trello, Jira and a deploy, and a local remote: what was pushed is what is graded.
- The first step of a change (what to change and how to check it) runs commands, as the mode allows, and
  edits nothing: it fetches what the request points to (a pull request's comments, a tracker's card, a
  service's errors) instead of guessing. Its file list is where to start, no longer a limit the change keeps to.
- A service with no connector for it is done with the project's own tools (its CLI, its scripts) instead of
  "No MCP tools are connected"; a Git action on shared branches and tags is finished on the remote.
- A task's end is said once, after the steps that follow it: a headless run exited before the pull request
  it was asked for was opened.
- The review validator, when it sets aside every candidate a draft cites, is asked once more, with more
  thought.
- A change kleene cannot scope from the repository alone (it needs a service's records, a file outside the
  project, a pull request to open) is no longer failed with "Task intake needs concrete files…": with Claude
  Code or Codex as the model, kleene asks, and on yes the agent does the request on its own (plain mode).
- A message typed while kleene works goes to the run in progress, as in Claude Code: the model reads it at the
  next step, "and post a comment to the PR" during a review posts the review when it is done, and one no model
  read before the run ended is asked next. Slash commands still wait their turn.
- Claude Code's keys in the terminal: Ctrl+R searches the history (reasoning moved to Ctrl+O), Ctrl+S stashes
  the prompt, Ctrl+G edits it in `$EDITOR`, Ctrl+K/Ctrl+Y cut and paste back, Ctrl+_ undoes, Alt+B/F/D move and
  cut by word, Ctrl+P/Ctrl+N walk the history, Ctrl+L redraws, Ctrl+Z suspends, Alt+P switches model, Esc Esc
  with text clears it into the history, Ctrl+D with text deletes forward.
- A folder's `AGENTS.md`/`CLAUDE.md` reaches the model the first time it opens a file in that folder, as in
  Claude Code, and `@path` imports in instruction files are read (to depth 5).
- A post or a push (`gh pr comment`, `git push`) is asked about in the terminal in every mode, automatic
  included, as Claude Code does; "always" allows its kind (`Shell(gh pr comment:*)`). `kleene run` refuses one
  no rule allows.
- A review of a pull request by its link reads the instruction files of that pull request's repository (at its
  base), not those of the folder kleene was started in; a review in a checkout also reads the ones beside the
  changed files. `CLAUDE.local.md`, `GEMINI.md`, `.cursorrules` and `.github/copilot-instructions.md` are read
  as `CLAUDE.md` and `AGENTS.md` are.
- Claude Code and Codex are given agents of their own for large work only (a review of 15 files and more, a task of
  four parts and more): each agent is a program that reads the project again, and a review of seven files sent 2.5M
  tokens. A served model is given them as before.
- Codex takes every form of an answer: a review failed on a list at the root of one.
- A dictated request that hands out agents goes on in the background: how it ends is said aloud all the same.
- Asked aloud how it goes while it works, kleene says what it is doing.
- What an answer has for the voice alone is no longer shown twice.
- An agent's own error text is waited for, not lost to a race; a cache count is not reset by a later one.

### Changed

- With no model named, kleene uses Codex. Your own model is any behind an OpenAI-compatible API, named with
  `KLEENE_BASE_URL` and `KLEENE_MODEL`.
- Changes and commands go ahead without asking; `--ask`, `"mode": "ask"` or `KLEENE_MODE=ask` to be asked.
- `chat`, when chosen for a message, runs the `reply` workflow (`general/reply.toml`) instead of states
  built into kleene.
- `/model` says which model is in use.

### Before

The engine, the terminal, the developer's workflows (`fix`, `implement`, `review`, `spike`), sessions,
memory, permissions, background agents and the bench.
