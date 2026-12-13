# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Docs](https://img.shields.io/badge/docs-vsdudakov.github.io%2Fkleene-2EC4B6.svg)](https://vsdudakov.github.io/kleene/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**A terminal agent for developers and 3D artists. It runs state machines instead of one loop, and you
can talk to it by voice, so your hands stay on your work.**

📖 **Documentation: [vsdudakov.github.io/kleene](https://vsdudakov.github.io/kleene/)**

**Install:** download for [macOS (.dmg), Windows (.exe) or Linux](https://github.com/vsdudakov/kleene/releases/latest)
([how](https://vsdudakov.github.io/kleene/getting-started/installation/)), or build it:

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
cd /path/to/your/project
kleene --model claude        # or codex, or a local model
```

## How it works

1. You say what you want, typed or [by voice](#voice).
2. The model picks a **workflow** for it.
3. The workflow is a state machine: the model proposes, the engine runs the tools and the checks and
   decides when the work is done.
4. No workflow fits? The request goes to the model as it was asked (**plain mode**).

## Workflows

### Developer

| Workflow | What it does |
| --- | --- |
| `fix` | Reproduces a bug, repairs it, runs the check, reviews its own change |
| `implement` | Plans and builds a feature, a refactor, tests or docs, then checks and reviews |
| `review` | Reviews a diff, a pull request or named code; reports findings, fixes nothing |
| `spike` | Investigates a bug or explains code from evidence; changes nothing |

### 3D artist

| Workflow | What it does |
| --- | --- |
| `model3d` | Builds a 3D model in Blender by sizes, references or photographs |
| `optimize` | Makes a model lighter for an engine, keeping its size, outline and UVs |
| `bake` | Bakes normals, colour, occlusion, roughness, metalness |
| `render` | Renders stills, a turnaround or a fly-through video |
| `texture` | Makes textures: seamless, with a normal map, packed into an atlas |
| `picture` | Edits a picture: removes an object, cuts the background away, upscales |
| `unity` | Works in a Unity project: assets, materials, prefabs, scenes, editor scripts |

The harness, not the model, measures the result: triangles, sizes, UVs and pixels against a brief.

### Services and general

| Workflow | What it does |
| --- | --- |
| `git` | Git with the project's own `git`: commits, branches, worktrees, history |
| `service` | Other services through your MCP servers |
| `chat`, `explore` | An answer from the conversation; a question the repository answers |
| `aside` | Speech the microphone heard that asks for nothing: ignored |
| `plain` | Nothing fits: `claude -p`, `codex exec` or one request to your endpoint, with nothing added |

### They are files of yours

The workflows kleene carries are in it. `kleene flows reset` writes them out to `~/.config/kleene/flows/`,
one folder per category, for you to change:

```text
~/.config/kleene/flows/
  developer/  artist/  services/  general/  prompts/
```

Edit a file to change a workflow, delete it to remove one, add a `.toml` to make your own (a new folder
is a new category). No build. A file you left as it was written is not yours: each kleene, of whatever
version, runs its own text of it, so two kleene running side by side never change each other's workflows.
kleene itself never writes there. `kleene flows` lists them, `kleene flows reset` restores the originals.
[Workflows guide →](https://vsdudakov.github.io/kleene/guides/workflows/)

## Your browser

In Chrome load [`extension/`](extension/) unpacked (chrome://extensions, Developer mode; `kleene browser
install` prints the folder). kleene can then open tabs, read pages, click, type and take screenshots in your own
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

| Model | How |
| --- | --- |
| Claude Code | `kleene --model claude` (`claude:opus`, `claude:sonnet`, `claude:haiku`) |
| Codex (the default) | `kleene --model codex` |
| Your own model, behind an OpenAI-compatible API | `KLEENE_BASE_URL=http://127.0.0.1:18000/v1 KLEENE_MODEL=<name>` (OpenAI-compatible, with tool calling) |

A model can be set per workflow in `settings.json`.
[Models →](https://vsdudakov.github.io/kleene/guides/models/) ·
[Configuration →](https://vsdudakov.github.io/kleene/guides/configuration/)

## Usage

```sh
kleene                                         # the terminal, in the current project
kleene run 'Explain how authentication works'  # one request, the workflow chosen for it
kleene fix --check 'cargo test -q' 'Fix the tax calculation'
kleene review                                  # uncommitted changes, else the branch's diff
kleene run --flow model3d 'A crate 1200 x 800 x 600 mm, under 2000 triangles: crate.glb'
kleene run --flow plain 'Convert notes.txt to CSV'
kleene voice say 'The tests pass.' --out hello.wav
```

In the terminal: `/help` for commands, `/model` to switch models, `/fix`, `/review`, `/model3d` and the
others to name a workflow, `/plain` to skip them. Changes and commands go ahead without asking; start
with `--ask` to be asked first.

## More

| | |
| --- | --- |
| [Installation](https://vsdudakov.github.io/kleene/getting-started/installation/) | From source or a release; what each system needs |
| [Quick start](https://vsdudakov.github.io/kleene/getting-started/quickstart/) | Commands and terminal controls |
| [An artist's work](https://vsdudakov.github.io/kleene/guides/artist/) | What is measured, and the tools |
| [MCP clients](https://vsdudakov.github.io/kleene/guides/mcp/) | Connecting services |
| [Benchmarks](https://vsdudakov.github.io/kleene/guides/benchmarks/) | `kleene-bench`: coding and artist suites |
| [Rust library](https://vsdudakov.github.io/kleene/guides/embedding/) | Embedding the engine, `kleene-core` |
| [Architecture](https://vsdudakov.github.io/kleene/architecture/) | The state machines, with diagrams |

## Status

Early development, version 0.1. Models are not bundled. Tested on macOS and Linux; built, not tested, on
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
| `crates/kleene-core` | The engine: sessions, workflows, models, tools, checks |
| `crates/kleene-core/flows` | The workflow templates, by category |
| `crates/kleene-bench`, `bench/` | The bench and its suites |
| `docs/` | The documentation site |

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

## License

[Apache License, Version 2.0](LICENSE).

The name is the Kleene star: small steps repeated until a stopping condition holds.
