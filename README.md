# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Docs](https://img.shields.io/badge/docs-vsdudakov.github.io%2Fkleene-2EC4B6.svg)](https://vsdudakov.github.io/kleene/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**A coding agent in the terminal, for developers and 3D artists, as Claude Code and Codex are, and you can
talk to it by voice, so your hands stay on your work.**

📖 **Documentation: [vsdudakov.github.io/kleene](https://vsdudakov.github.io/kleene/)**

**Install:** download for [macOS (.dmg: drag Kleene to Applications), Windows (.msi) or Linux (.deb, .tar.gz)](https://github.com/vsdudakov/kleene/releases/latest)
([how](https://vsdudakov.github.io/kleene/getting-started/installation/)), or build it:

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
cd /path/to/your/project
kleene --model claude        # or codex, or a local model
```

## How it works

One agent, in one loop: you say what you want, typed or [by voice](#voice); the model reads, runs, edits and
checks with kleene's tools until the work is done, and answers with what changed and how it was checked.

- **Its tools**: `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list, and agents of its own that work
  in the background (four at once), each on the model and effort you chose.
- **Its gate**: every change and command passes your rules (`allow` and `deny` in `settings.json`), your
  hooks and the mode (ask, auto, plan, accept edits). A push or a post is asked about unless a rule of yours
  allows it. Only your "no" or Esc stops the turn; a rule, a hook or nobody to ask refuses that one step, and the
  agent says what it did not do.
- **Other programs' tools**, over MCP: your servers, and kleene's own: [your browser](#your-browser) and
  [an artist's tools](#an-artists-work).
- **What you give it**, as files in `.kleene/` (and Claude Code's `.claude/`, read as written): skills
  (`skills/<name>/SKILL.md`, instructions for one kind of work), agents of your own (`agents/<name>.md`, a role
  with its instructions, tools and model), flows (`flows/<name>.toml`, a state machine that hands each step of the
  work to an agent; only you run one, `/flow`) and commands (`commands/<name>.md`). As in Claude Code, the agent
  reads a skill or gives work to an agent of yours when the work is one it is for; you type a skill, a flow or a
  command as `/<name>`, and name an agent with `@<name>` to have it do the work.
  [How →](docs/guides/using.md#skills)
- **What it keeps**: the conversation (`/resume`), each turn's files (`/rewind`), a memory per project and one
  of yours (`/remember`, `/memory`).
- **Where it works**: a folder you said you trust (asked on the first start in it); a Git worktree it makes goes in
  `.kleene/worktrees/<name>`.

## An artist's work

3D models, textures, pictures, bakes, renders and Unity projects, with Blender run and measured by kleene's
artist's tools. The agent reads the guide for the kind of work, makes the files, and measures and looks at
each before it says the work is done; pictures it changes by a script of its own.

| Tools (`art__…`) | What they do |
| --- | --- |
| `model_facts`, `model_views` | A model's size in mm, triangles, faults; seen from its sides |
| `blender`, `model_bake`, `model_render` | A script in Blender; maps baked; a still or a turnaround rendered |
| `image_generate`, `image_cutout` | A picture made from words; a subject cut out |
| `unity_check`, `unity_run` | A Unity project read as files; Unity run without its window |
| `guide` | How each kind of work is done: a model, a bake, a render, a texture, a picture, Unity |
| `asset_restore` | A file put back as it was |

[An artist's work →](https://vsdudakov.github.io/kleene/guides/artist/)

## Your browser

`kleene browser install` writes kleene's Chrome extension to `~/.config/kleene/extension`; in Chrome, open
chrome://extensions, turn on Developer mode and Load unpacked that folder (or unpack `kleene-extension-<version>.zip`
from a release and load it). kleene can then open tabs, read pages, click, type and take screenshots in your own
Chrome, with your sign-ins, in its own `kleene` tab group only. The browser is built in and deferred: its tools
are loaded when a task looks for them. See [ADR 0011](docs/adr/0011-the-browser-is-built-in-and-deferred.md).

## Voice

Made for work where the hands are busy: an artist keeps the pen and the mouse in Blender, says what is
needed, and hears the answer.

`kleene --voice` or `/voice`, and talk: there is nothing to say first, what you say is the request. Talk
in the room is kept out by its loudness, and what still comes through and asks for nothing is marked
*not a request* and ignored. A permission is asked aloud and answered aloud. Recognition (whisper.cpp)
and speech run on your computer, on macOS, Linux and Windows.

It speaks in **a voice of your own**, made from a recording: `~/.config/kleene/voice.json`. How words
are stressed and names are said is in `~/.config/kleene/speech.toml`, yours to edit.
[Voice guide →](https://vsdudakov.github.io/kleene/guides/voice/)

## Models

`/model` (Alt+P) chooses, and the choice is kept: Claude, Codex, or a model of an API, OpenAI's or any
compatible server's, asked for its endpoint and key. The first start asks.

| Model | How |
| --- | --- |
| Claude Code | `kleene --model claude` (`claude:opus`, `claude:sonnet`, `claude:haiku`) |
| Codex | `kleene --model codex` |
| OpenAI's API, or your own model behind an OpenAI-compatible one | `/model` → OpenAI API, or `KLEENE_BASE_URL=… KLEENE_MODEL=<name>` (`KLEENE_API_KEY` for its key) |

[Models →](https://vsdudakov.github.io/kleene/guides/models/) ·
[Configuration →](https://vsdudakov.github.io/kleene/guides/configuration/)

## Usage

```sh
kleene                                         # the terminal, in the current project
kleene run 'Explain how authentication works'  # one request, nobody at the screen
kleene run --json --then 'and open a PR' 'Fix the tax calculation'
kleene voice say 'The tests pass.' --out hello.wav
```

In the terminal: `/help` for commands, `/model` to switch models, `/fix` and `/review` as short requests,
`/bg` for an agent in the background (Ctrl+B sends the turn at work there), `/rewind` (or Esc Esc) to go back to
before a turn, `/<skill>` and `@<agent>` for your own skills and agents, `/flow` for your flows. Changes and commands go ahead without asking; start with `--ask` to be asked first.

## More

| | |
| --- | --- |
| [Installation](https://vsdudakov.github.io/kleene/getting-started/installation/) | From source or a release; what each system needs |
| [Quick start](https://vsdudakov.github.io/kleene/getting-started/quickstart/) | Commands and terminal controls |
| [Working with kleene](https://vsdudakov.github.io/kleene/guides/using/) | A trusted folder, worktrees, skills, agents and flows of your own |
| [An artist's work](https://vsdudakov.github.io/kleene/guides/artist/) | What is measured, and the tools |
| [MCP clients](https://vsdudakov.github.io/kleene/guides/mcp/) | Connecting services |
| [Benchmarks](https://vsdudakov.github.io/kleene/guides/benchmarks/) | `kleene-bench`: coding and artist suites |
| [Rust library](https://vsdudakov.github.io/kleene/guides/embedding/) | Embedding the agent core, `kleene-core` |
| [Architecture](https://vsdudakov.github.io/kleene/architecture/) | The core, the gate, the MCP servers |

## Status

Early development, version 0.2. Models are not bundled. Tested on macOS and Linux; built, not tested, on
Windows. Open work is in [TASKS.md](TASKS.md), changes in [CHANGELOG.md](CHANGELOG.md).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

| Directory | What is there |
| --- | --- |
| `crates/kleene` | The command line, the terminal, the voice |
| `crates/kleene-core` | The agent core: the chat, the loop, the tools, the gate, the MCP client, models |
| `crates/kleene-art` | An artist's tools, served as `kleene art mcp` |
| `crates/kleene-bench`, `bench/` | The bench and its suites |
| `docs/` | The documentation site |

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

## License

[Apache License, Version 2.0](LICENSE).

The name is the Kleene star: small steps repeated until the work is done.
