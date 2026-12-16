# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Docs](https://img.shields.io/badge/docs-vsdudakov.github.io%2Fkleene-2EC4B6.svg)](https://vsdudakov.github.io/kleene/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**A coding agent in your terminal that also uses your browser.**
It works with **Claude Code, Codex or any OpenAI-compatible model**, runs **agents, skills and state-machine flows
of your own**, and is made for **full-stack developers and 3D artists**. You can talk to it, too.

```text
⎛ █ ▄▀ ⎞✱  kleene · claude:opus · ~/projects/shop
⎜ █▀▄  ⎟
⎝ ▀  ▀ ⎠

› the checkout total is wrong when a quantity is more than one; check it in the app

● Shell       npm test -- pricing                       fails, as reported
● Edit        src/domain/pricing.ts
● Shell       npm test                                  passes
● browser     open localhost:3000/cart · click "Checkout" · screenshot
  Fixed: the total summed prices without the quantity. Tests pass, and the cart in your Chrome
  shows 3 × $12.00 = $36.00.
```

📖 **[Documentation](https://vsdudakov.github.io/kleene/)** ·
⬇️ **[Download](https://github.com/vsdudakov/kleene/releases/latest)** ·
🧩 **[Changelog](CHANGELOG.md)**

## Why kleene

| | |
| --- | --- |
| 🧠 **Any model** | Claude Code or Codex with the plan you already pay for, or an API: OpenAI's, or your own server (vLLM, Ollama, LM Studio, OpenRouter). `/model` switches in a second. |
| 🌐 **Your browser** | It opens your app in **your own Chrome**, with your sign-ins, clicks through it, reads it and takes screenshots, in its own tab group. |
| 🧩 **Agents, skills, flows** | Claude Code's skills and subagents work as written. **Flows** are state machines of your own: each step goes to an agent, and the next step follows from its report. |
| 🛠️ **Full-stack** | Code, tests, the shell, the dev server and the browser in one loop: it changes the code, runs the check and looks at the result before it says it is done. |
| 🎨 **3D artists** | Blender run and measured by its own tools: models, textures, bakes, renders, pictures and Unity projects, each measured and looked at. |
| 🎙️ **Voice** | Talk instead of typing, and hear the answer, in a voice of your own. Everything runs on your computer. |
| 🛡️ **Your rules** | Every change and command goes through your `allow`/`deny` rules, your hooks and the mode (manual, accept edits, plan, auto, as in Claude Code). A push or a post is asked about unless a rule of yours allows it. |

## Set it up in three steps

### 1. Install

```sh
brew install vsdudakov/tap/kleene                       # macOS, Linux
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
  - **Claude**: Claude Code, signed in (`npm i -g @anthropic-ai/claude-code`), then Opus, Sonnet or Haiku.
  - **Codex**: Codex, signed in (`npm i -g @openai/codex`).
  - **OpenAI API**: the endpoint (OpenAI's is filled in), your API key, then a model from the endpoint's list.

The answers are kept. The API key stays on your computer (`~/.config/kleene/keys.json`, readable only by you) and
is sent only to the endpoint it was entered for. `/model` changes the model at any time.

### 3. Connect your Chrome

```sh
kleene browser install
```

It writes the extension to `~/.config/kleene/extension`. In Chrome, open `chrome://extensions`, turn on
**Developer mode**, click **Load unpacked** and choose that folder. You do this once; after an update, press ↻ on
the extension. (Each release also has `kleene-extension-<version>.zip` to unpack and load. Edge, Brave and Arc
load it the same way.)

**Optional:** [voice](https://vsdudakov.github.io/kleene/guides/voice/) (`kleene --voice`) ·
[Blender for 3D work](https://vsdudakov.github.io/kleene/guides/artist/) ·
[your MCP servers](https://vsdudakov.github.io/kleene/guides/mcp/)

**Typed in the wrong keyboard layout?** Ctrl+T turns the word before the cursor (`ghbdtn` → «привет»), and
`/layout-switch on` does it as you type, as Punto Switcher does: short words too (`lf` → «да»), names and the
trade's words (`git`, `ls`, `R`) left as they are. The system's layout is not touched.

## Models

| Model | How |
| --- | --- |
| Claude Code | `/model` → Claude, or `kleene --model claude`: the model each request needs (or one by name: `claude:fable`, `claude:opus`, `claude:sonnet`, `claude:haiku`, `claude:default`) |
| Codex | `/model` → Codex, or `kleene --model codex`: likewise (`codex:default`, `codex:<model>`) |
| OpenAI API | `/model` → OpenAI API: endpoint, key, model |
| Your own server | `/model` → OpenAI API with its URL, or `KLEENE_BASE_URL=http://127.0.0.1:8000/v1 KLEENE_MODEL=<name>` |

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

[Skills, agents and flows →](https://vsdudakov.github.io/kleene/guides/using/#skills)

## For full-stack work

One agent with the tools of the whole stack: `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list,
agents in the background (four at once, `/bg` or Ctrl+B), and your browser. It runs the tests, starts the server,
opens the page, and fixes what it sees. Each turn's files can be rewound (`/rewind`, Esc Esc), a conversation
resumed (`/resume`), and a memory is kept per project (`/remember`).

```sh
kleene                                                    # the terminal, in this project
kleene run 'Explain how authentication works'             # one request, nobody at the screen
kleene run --json --then 'and open a PR' 'Fix the tax calculation'
```

## For 3D artists

Blender run and measured by kleene's artist's tools: the agent reads the guide for the kind of work, makes the
files, and measures and looks at each before it says the work is done.

| Tools (`art__…`) | What they do |
| --- | --- |
| `model_facts`, `model_views` | A model's size in mm, triangles and faults; views from its sides |
| `blender`, `model_bake`, `model_render` | A script in Blender; baked maps; a still or a turnaround |
| `image_generate`, `image_cutout` | A picture made from words; a subject cut out |
| `unity_check`, `unity_run` | A Unity project read as files; Unity run without its window |

With `/voice` your hands stay on the pen and the mouse: say “kleene”, what is needed and
“over and out”, and hear the answer. It hears and speaks English, or Russian after `/voice-language ru`.
[An artist's work →](https://vsdudakov.github.io/kleene/guides/artist/) ·
[Voice →](https://vsdudakov.github.io/kleene/guides/voice/)

## Documentation

| | |
| --- | --- |
| [Installation](https://vsdudakov.github.io/kleene/getting-started/installation/) | Every system, and setting everything up |
| [Quick start](https://vsdudakov.github.io/kleene/getting-started/quickstart/) | Commands and keys |
| [Working with kleene](https://vsdudakov.github.io/kleene/guides/using/) | Trusted folders, worktrees, skills, agents and flows |
| [Models](https://vsdudakov.github.io/kleene/guides/models/) | Claude, Codex, OpenAI API, your own server |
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

*The name is the Kleene star: small steps, repeated until the work is done.*
