# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Docs](https://img.shields.io/badge/docs-vsdudakov.github.io%2Fkleene-2EC4B6.svg)](https://vsdudakov.github.io/kleene/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**One coding agent over Claude Code, Codex and your own local models, with one memory and one history.**
It picks the model and effort each request needs, works in **your own Chrome**, runs **skills, agents and
state-machine flows of your own**, listens and speaks, and has tools for **3D artists**.

![kleene: Claude Code fixes a bug and runs the tests, then /model codex, and Codex commits the fix in the same conversation](docs/assets/demo.gif)

📖 **[Documentation](https://vsdudakov.github.io/kleene/)** ·
⬇️ **[Download](https://github.com/vsdudakov/kleene/releases/latest)** ·
🧩 **[Changelog](CHANGELOG.md)**

## Why kleene

| | |
| --- | --- |
| 🔁 **Claude and Codex, one memory** | Use the plans you already pay for. The conversation and the project's memory are kept by kleene, not by the client: when one is down or out of limit, `/model codex` goes on **in the same conversation**. |
| ⚡ **Auto model, auto effort** | Each request is judged first: a commit goes to a light model, an unclear bug to a strong one. On our quick tasks: [a much lower cost, and with Claude about half the tokens](#auto-the-model-and-the-effort), with nothing to choose. |
| 🌐 **Your browser, with any model** | An extension for **your own Chrome**, with your sign-ins, as Claude has, and it works with Codex and local models too: opens your app, clicks, reads, takes screenshots, in its own tab group. |
| 🏠 **Local models** | Any OpenAI-compatible server (vLLM, Ollama, LM Studio, llama.cpp). Broken tool calls of small models are mended, and the context is kept small and cached. |
| 🧩 **Skills, agents, flows** | Claude Code's skills and subagents work as written. **Flows** are state machines of your own: you draw the graph, and choose which agent and which model works in each step. |
| 🎙️ **Voice** | Say what you need and hear the answer, when your hands are busy or you cannot look at the screen. English and Russian, recognized and spoken on your computer. |
| 🎨 **3D artists** | Blender and Unity as tools: models, textures, bakes, renders and pictures, each measured and looked at. |
| 🛠️ **Full-stack** | Code, tests, the shell, the dev server and the browser in one loop: it looks at the result before it says it is done. |
| 🛡️ **Your rules** | Every change and command passes your `allow`/`deny` rules, your hooks and the mode (manual, accept edits, plan, auto). A push or a post is asked about unless a rule of yours allows it. `/rewind` takes back a turn. |

In your browser: it opens the page, clicks, reads what it shows, fixes the code and checks again.

![kleene opens the cart in Chrome, presses Checkout and sees a wrong total, fixes the code, reloads, and checks the total again](docs/assets/demo-browser.gif)

### Why "kleene"

After the **Kleene star**, the `*` of regular expressions, named for the mathematician Stephen Cole Kleene: `a*` is
`a` repeated as many times as it takes. The agent works the same way: one small step (read, edit, run, check),
repeated until the work is done. Kleene also proved that regular expressions and finite state machines describe the
same things, and a [flow](#agents-skills-and-flows-of-your-own) here is a state machine of your own. The ✱ in the
logo is his star.

## Set it up in three steps

### 1. Install

```sh
brew install vsdudakov/tap/kleene                       # macOS (Apple silicon), Linux
scoop bucket add kleene https://github.com/vsdudakov/scoop-bucket; scoop install git kleene   # Windows
```

**Ubuntu, Debian** (Ubuntu 20.04, Debian 12 and later):

```sh
curl -fsSL https://vsdudakov.github.io/packages/kleene.gpg | sudo tee /usr/share/keyrings/kleene.gpg > /dev/null
echo "deb [signed-by=/usr/share/keyrings/kleene.gpg] https://vsdudakov.github.io/packages/deb stable main" \
  | sudo tee /etc/apt/sources.list.d/kleene.list
sudo apt update && sudo apt install kleene
```

**RHEL, Rocky, Alma** (8 and later), **Fedora**:

```sh
sudo curl -fsSLo /etc/yum.repos.d/kleene.repo https://vsdudakov.github.io/packages/rpm/kleene.repo
sudo dnf install kleene
```

Or download from the [release](https://github.com/vsdudakov/kleene/releases/latest) (`.tar.gz`, `.deb`, `.rpm`,
`.msi`), or build it: `cargo install --git https://github.com/vsdudakov/kleene --locked kleene`.

### 2. Start it in a project

```sh
cd /path/to/your/project
kleene
```

On the first start it asks two things, each on one card:

- **Do you trust this folder?** It will read the files there and use what the project sets up.
- **Which model should do the work?**
  - **Claude**: Claude Code, signed in (`npm i -g @anthropic-ai/claude-code`), then Auto (the model each
    request needs), Claude Code's default, or Fable, Opus, Sonnet or Haiku.
  - **Codex**: Codex, signed in (`npm i -g @openai/codex`), then Auto or Codex's default.
  - **Cursor** uses your signed-in Cursor agent. Choose Auto, Default or a specific model.
  - **Local / API** lets you enter a server URL, an optional key and a model. The default URL points to OpenAI.

The answers are kept. The API key stays on your computer (`~/.config/kleene/keys.json`, readable only by you) and
is sent only to the endpoint it was entered for. `/model` changes the model at any time.

### 3. Connect your Chrome

```sh
kleene browser install
```

It writes the extension to `~/.config/kleene/extension`. In Chrome, open `chrome://extensions`, turn on
**Developer mode**, click **Load unpacked** and choose that folder. You do this once; after an update, run
`kleene browser install` again and press ↻ on the extension. (Edge, Brave and Arc load it the same way;
`kleene browser install firefox` is for Firefox.)

**Optional:** [voice](https://vsdudakov.github.io/kleene/guides/voice/) (`kleene --voice`) ·
[Blender for 3D work](https://vsdudakov.github.io/kleene/guides/artist/) ·
[your MCP servers](https://vsdudakov.github.io/kleene/guides/mcp/)

**Typed in the wrong keyboard layout?** Ctrl+T turns the word before the cursor (`ghbdtn` → «привет»), and
`/settings layout on` does it as you type, as Punto Switcher does: short words too (`lf` → «да»), names and the
trade's words (`git`, `ls`, `R`) left as they are. A command is in English whatever the layout is, always: `/рудз`
is `/help`, `!пше ыефегы` is `!git status`. The system's layout is not touched.

## Models

| Model | How |
| --- | --- |
| Claude Code | `/model` → Claude, or `kleene --model claude`: the model each request needs (or one by name: `claude:fable`, `claude:opus`, `claude:sonnet`, `claude:haiku`, `claude:default`) |
| Codex | `/model` → Codex, or `kleene --model codex`: likewise (`codex:default`, `codex:<model>`) |
| Cursor | `/model` → Cursor, or `kleene --model cursor` |
| OpenAI API | `/model` → Local / API with the OpenAI endpoint and your key |
| Your own server | `/model` → Local / API with its URL, or `KLEENE_BASE_URL=http://127.0.0.1:8000/v1 KLEENE_MODEL=<name>` |

### One memory, whichever works

Conversations (`~/.kleene/projects/<project>/sessions/`) and memory (`~/.kleene/projects/<project>/memory/`) are plain files, the same for every
model. Claude has reached its limit? `/model codex`, and the next message goes on where you were; `/resume` opens an
earlier conversation with any model. The agent notes by itself what took it effort to find out, and the next
conversation knows it, whoever does the work. The footer shows what is left of your plan and when it resets.

### Auto: the model and the effort

With `claude` or `codex`, a light model first judges how hard the request is, and one model does the whole turn:

| The request | Claude | Codex | Effort |
| --- | --- | --- | --- |
| small: a question, a commit | Haiku | `gpt-6.2-sol` | low |
| usual: a fix, a small feature | Sonnet | `gpt-6.2-sol` | medium |
| hard: a review, an unclear bug | Opus | `gpt-6.3-astra` | medium |
| hardest: long work of many parts | Fable | `gpt-6.3-astra` | high |

On our 13 quick tasks `claude:auto` passed all of them with about half the tokens of Claude Code's default model, at
about 2¢ a task instead of 11¢ (API prices). `codex:auto` costs about 60% less than Codex's default, but does not use
fewer tokens ([the measurements](docs/adr/0006-the-model-is-chosen-by-the-request.md)). Inside one client, a model
that is out of its limit is passed over for another.

### Local and small models

With a model of your own server, kleene makes up for what small models get wrong:

- tool calls with broken JSON (a missing brace, a raw line break, a stray comma) are mended and run;
- an edit whose indentation is off still applies, and one that misses is answered with the nearest lines;
- old tool results are shortened and the beginning of the prompt stays the same, so the server's prefix cache holds
  (`--context-tokens` sets the size);
- `auto` effort thinks harder on a turn's first step and after a failed call, and answers the rest quickly;
- a [flow](#agents-skills-and-flows-of-your-own) keeps long work on a fixed path.

It is tried on `inkling-2-mini` with kleene's own [bench](https://vsdudakov.github.io/kleene/guides/benchmarks/). The
server must stream and support tool calls.

[Models →](https://vsdudakov.github.io/kleene/guides/models/)

## Agents, skills and flows of your own

They are files in `.kleene/` (and Claude Code's `.claude/`, read as they are):

| | File | Used |
| --- | --- | --- |
| **Skill**: instructions for one kind of work | `skills/<name>/SKILL.md` | by the agent when the work calls for it, or by you: `/<name>` |
| **Agent**: a role with its instructions, tools and model | `agents/<name>.md` | by the agent when the work is its, or by you: `@<name> <task>` |
| **Flow**: a state machine of agents | `flows/<name>.toml` | by you: `/flow <name> <input>` |
| **Command**: a request kept under a name | `commands/<name>.md` | by you: `/<name>` |

A flow: find the bugs, fix them, review, and go back to fixing until the reviewer approves.

```toml
description = "Find the bugs, fix them, have the fix reviewed"
start = "find"

[states.find]
agent = "bug-hunter"
task = "Find the bugs in: {input}"
next = "fix"

[states.fix]
task = "Fix these bugs: {find}"
next = "review"

[states.review]
agent = "reviewer"
task = "Review the uncommitted fix of: {find}"
on = { approved = "done", changes = "fix" }
```

The graph is yours and fixed: the model cannot skip a step or make up a new one, and where the path forks, the step's
report picks one of the ways you gave. This helps most with small local models, which lose their way in long work.
Each step can have a model of its own, set in its agent's file: let a local model find and fix, and a strong one
review.

```markdown
---
name: reviewer
description: Reviews a change for bugs
tools: Read, Grep, Glob, Bash
model: claude:opus
---
You review code. Read the diff, then …
```

[Skills, agents and flows →](https://vsdudakov.github.io/kleene/guides/using/#skills)

## For full-stack work

One agent with the tools of the whole stack: `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list,
agents in the background (four at once, `/bg`), and your browser. It runs the tests, starts the server,
opens the page, and fixes what it sees. Each turn's files can be rewound (`/rewind`, Esc Esc), a conversation
resumed (`/resume`), and a memory is kept per project (`/remember`).

```sh
kleene                                                    # the terminal, in this project
kleene run 'Explain how authentication works'             # one request, nobody at the screen
kleene run --json --then 'and open a PR' 'Fix the tax calculation'
```

## Voice

`/voice`, then: “**Kleene**, run the tests and fix what fails. **Kleene, send**.” It says what it is going to do, works,
and tells you what came of it.

- **For busy hands**: draw or model, and keep the pen and the mouse.
- **Without looking at the screen**: answers, questions and permissions are spoken, and you answer by voice.
- **English and Russian**, with a developer's and an artist's terms understood in Russian speech.
- **On your computer**: the recognition and the voice run locally; only the text goes to the model.
- **A voice of your own**: kleene's voice is a file made from a ten-second recording; put another
  [BlueTTS](https://huggingface.co/notmax123/BlueV3-onnx) voice in `~/.config/kleene/voice.json` and it speaks with that.

[Voice →](https://vsdudakov.github.io/kleene/guides/voice/)

## For 3D artists

Blender run and measured by kleene's artist's tools: the agent reads the guide for the kind of work, makes the
files, and measures and looks at each before it says the work is done.

```sh
kleene run 'A shipping crate 1200 x 800 x 600 mm for Unity, under 2000 triangles: crate.glb'
kleene run 'A seamless old plaster texture 1024 with its normal map'
```

| Tools (`art__…`) | What they do |
| --- | --- |
| `model_facts`, `model_views` | A model's size in mm, triangles and faults, and how much of its source's outline it keeps; views from its sides |
| `blender`, `model_bake`, `model_render` | A script in Blender; baked maps; a still or a turnaround |
| `image_generate`, `image_cutout` | A picture made from words (by Codex, or a command of yours); a subject cut out (macOS) |
| `unity_check`, `unity_run` | A Unity project read as files; Unity run without its window |
| `asset_restore` | A file as it was before a tool wrote over it (the last twelve versions) |

You need Blender, and Unity for `unity_run`.
[An artist's work →](https://vsdudakov.github.io/kleene/guides/artist/)

## Documentation

| | |
| --- | --- |
| [Installation](https://vsdudakov.github.io/kleene/getting-started/installation/) | Every system, and setting everything up |
| [Quick start](https://vsdudakov.github.io/kleene/getting-started/quickstart/) | Commands and keys |
| [Working with kleene](https://vsdudakov.github.io/kleene/guides/using/) | Trusted folders, worktrees, skills, agents and flows |
| [Models](https://vsdudakov.github.io/kleene/guides/models/) | Claude, Codex, Cursor, Local / API |
| [Your browser](https://vsdudakov.github.io/kleene/guides/browser/) | The Chrome extension and its tools |
| [Configuration](https://vsdudakov.github.io/kleene/guides/configuration/) | Rules, hooks, modes, settings |
| [MCP](https://vsdudakov.github.io/kleene/guides/mcp/) · [Voice](https://vsdudakov.github.io/kleene/guides/voice/) · [3D](https://vsdudakov.github.io/kleene/guides/artist/) | Services, talking, Blender and Unity |
| [Benchmarks](https://vsdudakov.github.io/kleene/guides/benchmarks/) · [Rust library](https://vsdudakov.github.io/kleene/guides/embedding/) · [Architecture](https://vsdudakov.github.io/kleene/architecture/) | How it is measured and built |

## Status

Version 1.0. Tested on macOS and Linux; on Windows it is built and installed by CI, and used less. Open work is in
[TASKS.md](TASKS.md), changes in [CHANGELOG.md](CHANGELOG.md).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

| Directory | What is there |
| --- | --- |
| `crates/kleene` | The command line, the terminal, the browser bridge, the voice |
| `crates/kleene-core` | The agent core: the loop, the tools, the gate, the MCP client, the models |
| `crates/kleene-art` | The artist's tools, served as `kleene art mcp` |
| `crates/kleene-bench`, `bench/` | The bench and its suites |
| `extension/` | The Chrome extension |
| `docs/` | The documentation site |

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Apache License 2.0](LICENSE)
