# Kleene

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Docs](https://img.shields.io/badge/docs-vsdudakov.github.io%2Fkleene-2EC4B6.svg)](https://vsdudakov.github.io/kleene/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**A terminal coding agent that runs explicit state machines: workflows in TOML that are files of yours,
chosen for each request by the model. For local OpenAI-compatible models, Claude Code and Codex.**

📖 **Documentation: [vsdudakov.github.io/kleene](https://vsdudakov.github.io/kleene/)**

Most coding agents are one loop: the model calls tools until it says it is done. Kleene puts a state
machine between the model and the work. A workflow is a TOML file: model steps with the tools each may use,
harness steps (context, checks, hygiene), and the rules between them. The model proposes; the engine controls
tools, permissions, verification and stopping conditions.

Kleene runs the workflows in your settings (`~/.config/kleene/flows/`, by category: `general`, `developer`,
`artist`, `services`). Above them is one chooser: the model reads the request and the workflows' descriptions
and names one. When none fits, the request goes to the model as it was asked, with nothing of kleene's in
between.

**Status:** early development, version 0.1. Model weights and inference servers
are not bundled. Typed task and repair pipelines are experimental and have not
passed the project's comparative benchmark acceptance gates. See [TASKS.md](TASKS.md).

[Quick start](#quick-start) · [Workflows](#workflows) ·
[Architecture and flow diagrams](docs/architecture.md) ·
[Architecture decisions](docs/adr/README.md) ·
[Contributing](CONTRIBUTING.md) · [Benchmarks](bench/README.md) ·
[Changelog](CHANGELOG.md) · [Security](SECURITY.md)

## Features

- **Workflows that are files of yours**: change, remove or add a state machine in TOML, with no build.
- **Any model**: a local OpenAI-compatible endpoint, Claude Code or Codex, chosen per workflow if you like.
- **A developer's workflows**: `fix`, `implement`, `review`, `spike`, ended by a passing check and a
  review of the change, not by the model saying so.
- **An artist's workflows**: 3D models, textures, pictures, bakes, renders and Unity projects, measured by
  the harness against a brief (Blender, the files' own pixels).
- **Plain mode** for what no workflow is for: `claude -p`, `codex exec` or one request to the endpoint.
- **A voice**: talk instead of typing, answered aloud in a voice of your own, all on your computer.
- Interactive terminal, headless commands, and JSON events; MCP clients; sessions, project memory,
  permissions, background agents, and isolated work units.
- An embeddable core (`kleene-core`) with replaceable models, tools, indexes, and event consumers.
- A bench (`kleene-bench`) of coding and artist tasks graded apart from the agent.

## Quick start

Requirements: Git, [Rust via rustup](https://rustup.rs/), and a model: an OpenAI-compatible
server with streaming chat completions and tool calling, or Claude Code or Codex signed in
(`kleene --model claude`, [below](#claude-code-and-codex-as-the-model)). Rustup uses the toolchain
pinned in [rust-toolchain.toml](rust-toolchain.toml). CI runs the tests on Linux and
macOS and builds for Windows. A tag `v*` is built for macOS (Apple silicon and
Intel), Linux (x86-64 and arm64) and Windows (x86-64) and published as a
[release](https://github.com/vsdudakov/kleene/releases) with its checksums.

On Linux, building needs the sound library's headers (`libasound2-dev`). On
Windows, commands and checks run through `sh`: install Git for Windows and have
its `sh` on the path. Windows is built, not tested.

```sh
git clone https://github.com/vsdudakov/kleene.git
cd kleene
cargo install --path crates/kleene --locked

export KLEENE_BASE_URL=http://127.0.0.1:18000/v1
export KLEENE_MODEL=inkling-2-mini

cd /path/to/your/project
kleene
```

These endpoint and model values are also the defaults. For a remote server,
establish its SSH tunnel first. The terminal checks connectivity and displays
an error when the endpoint is unavailable.

### Claude Code and Codex as the model

Instead of an endpoint, Kleene can ask the terminal agents you are signed in
to, run headless (`claude -p`, `codex exec`), one process a model call:

```sh
kleene --model claude            # Claude Code's own default model
kleene --model claude:opus       # or KLEENE_MODEL=claude:opus
kleene --model codex             # Codex's default; codex:<model> names one
```

`/model claude:sonnet` switches in a running terminal. The agent is used as a
model only: its own tools, settings, hooks and MCP servers are left out, the
workflow step's tools are offered to it, and a call it makes is read from its
output and run by Kleene's engine under Kleene's permissions. Each call sends
the conversation again as a transcript, so it costs the agent's allowance like
any use of it. Codex reports no token count for a reply that calls tools, and
neither agent takes a reply limit: `max_tokens` is not applied. Scripted tests
cover the agents' recorded output; `cargo test -p kleene-core --test agents_live
-- --ignored` asks the agents themselves.

To update, run in the Kleene checkout, then restart open Kleene sessions:

```sh
git pull --ff-only origin main
cargo install --path crates/kleene --locked --force
```

## Usage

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

### Terminal controls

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

### What a change must not leave behind

Before a change is checked, the lines it added are looked over for what a
pre-commit hook refuses: a private key or a token, a debugger's stop
(`breakpoint()`, `debugger;`, `dbg!`), an unresolved merge mark, a line
crediting an AI. What is found goes back to the model, twice at most, and is
shown to you either way.

### Voice

`/voice` (or `kleene --voice`) lets you talk instead of typing, on macOS, Linux
and Windows; everything runs on your computer. Say a model's name, «Клод» or «Кодекс», then
what to do: a tone confirms the name, two tones the prompt once you have been
quiet for two seconds. The prompt goes to the main conversation, to Claude
Code or Codex as named, and the result is said aloud. For twenty seconds after
an answer a follow-up needs no name. «Стоп» silences it, «отмена» drops a
dictation or stops the run, «повтори», «подробнее» and «новая сессия» do what
they say after a name. A permission is asked aloud: «да», «да, всегда», «нет»,
or «прочитай целиком» for the whole command; the keyboard answers it as well.

It needs whisper.cpp's `whisper-server` on the path (`brew install whisper-cpp`
on macOS) and the model
[`ggml-large-v3-turbo.bin`](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin)
in `~/.cache/kleene/voice/` (or `KLEENE_WHISPER_MODEL`).

It speaks with a voice of its own: [BlueTTS](https://huggingface.co/notmax123/BlueV3-onnx) (MIT), Russian and
English, run on your computer's processor (its model, 220 MB, is fetched once to `~/.cache/kleene/voice/blue/`).
Two files say how, both written out to `~/.config/kleene/` at the first start and yours from then on:

| File | What it is |
| --- | --- |
| `voice.json` | The voice: a print made from a recording of someone speaking. Put another voice's file there to change it; remove it and the system's voice speaks (the table below). `KLEENE_VOICE` names another file. |
| `speech.toml` | How words are said that would be said wrong: which vowel a word is stressed on («деплОй»), two words written as one («бэкофис»), names written as they are said (`nginx` is "engine X"), numbers in the genitive («до 82 раз»). Read at each start: nothing is built. |

`KLEENE_VOICE_SPEED` (0.5 to 2; 1.1 unless said) is how fast it speaks, `KLEENE_VOICE_LIVE` (0 to 1) how lively.
`kleene voice say "a text" --out a.wav` says a text into a sound file, to hear a voice or a rule without a
microphone; `kleene voice reset` puts both files back as they came. A newer kleene replaces only a file you have
not changed.

| System | The microphone and the speakers | Speech without a voice file |
| --- | --- | --- |
| macOS | A small app of kleene's own, built at the first start (Xcode's command line tools); macOS asks permission for it once. What it plays is taken out of what it hears, so you can speak over the voice | `say` |
| Linux | The default devices (ALSA, or PulseAudio and PipeWire through it) | `espeak-ng` |
| Windows | The default devices (WASAPI) | Windows's own synthesizer |

On Linux and Windows nothing takes the voice out of what the microphone hears,
so the microphone is given silence while the voice speaks: wait for it to
finish, or stop it from the keyboard. Speech
quieter than yours by 10 dB is taken for the room's and ignored;
`KLEENE_VOICE_LEVEL` (dB) fixes that line. Recognition expects Russian with
English terms.

Large pastes appear as `[Pasted text · N lines]`; the model receives the full text.
The footer shows the actual effort of the agent being viewed and returns to the
configured default when its run ends.

## Workflows

| Automatic choice | Purpose |
| --- | --- |
| `chat` | Answer or clarify from conversation; no tools in automatic mode |
| `review` | Review a local diff, GitHub PR, or described existing behavior |
| `spike` | Investigate a bug or explain code using evidence and private experiments |
| `fix` | Reproduce, repair, verify, self-review, and repair remaining findings |
| `implement` | Plan, implement with agents when useful, verify, and self-review |
| `git` | Perform the requested Git operation through configured MCP clients |
| `service` | Query or operate other configured MCP services |
| `model3d` | Build a 3D model in Blender by sizes, reference pictures or photographs |
| `texture` | Make a texture: generated, seamless, with a normal map, packed into an atlas |
| `picture` | Work on a picture: remove an object, cut the background away, upscale |
| `optimize` | Make a 3D model lighter for an engine, keeping its size, outline and UVs |
| `bake` | Bake maps for a model (normals, colour, occlusion, roughness, metalness), or bake again |
| `render` | Render a model or scene: stills, light, a turnaround or a fly-through video |
| `unity` | Work in a Unity project: assets, materials, prefabs, scenes, editor scripts |
| `plain` | No workflow fits: Claude Code or Codex does the request on its own, as it was asked |

### The workflows are files of yours

The workflows this program carries are templates. At its first start it writes them out to
`~/.config/kleene/flows/`, by category, and from then on the workflows there are the workflows there are:

```text
~/.config/kleene/flows/
  general/    chat.toml  explore.toml  plain.toml
  developer/  fix.toml  implement.toml  review.toml  spike.toml  self-review.toml
  artist/     model3d.toml  texture.toml  picture.toml  optimize.toml  bake.toml  render.toml  unity.toml
  services/   git.toml  service.toml
  prompts/    the prompts the workflows name
```

- **Change one**: edit its file. A newer kleene replaces only the files you have not changed, and says which
  of yours it left.
- **Remove one**: delete its file. It is no longer chosen or run, and it does not come back.
- **Add one**: put a `.toml` in a category folder (a new folder is a new category). With a `description`
  line it is chosen for requests like any other; without one it is run by name (`/run <name> <task>`).
- **For one project**: `<project>/.kleene/flows/`, read first.

`description` says when the workflow is chosen, in the words the chooser reads; `intent` (`read`, `change`
or `operation`) says what its work always is. `kleene flows` lists what there is; `kleene flows reset`
puts every template back as it came.

A request no workflow is for goes to `plain`: `claude -p` or `codex exec` run in the project with their own
instructions and tools, the request given as it was asked, nothing of kleene between them and the task (no
prompt, no tool, no gate; changes and commands in the project go ahead unless kleene was started with
`--ask`, when the agent only reads). `/plain <request>` and `kleene run --flow plain` ask for it by name.
With a model of an endpoint (`KLEENE_MODEL` that is not `claude` or `codex`) the request is sent to that model
through its API as it was asked: what was said before and the request, no prompt of kleene's and no tool.
Remove `general/plain.toml` and such a request is answered as `chat` again.

The same names are terminal commands (`/review`, `/spike`, `/fix`, `/implement`,
`/plain`, `/git`, `/service`, `/model3d`, `/texture`, `/picture`, `/optimize`, `/bake`, `/render`, `/unity`) and headless
subcommands (the artist's seven through `kleene run --flow <name>`). `/review <description>` reviews
existing logic even with no diff; `/review --base main` selects changes.
`kleene mcp` serves Kleene's own tools; it does not run an MCP client request.
The internal `self-review` stage is used by development tasks. Old workflow
aliases and local commit/recovery entrypoints have been removed.

```mermaid
flowchart LR
    Input[User request] --> Auto{Automatic?}
    Auto -->|yes| Classifier[Model selects flow]
    Auto -->|explicit command| Flow[Workflow engine]
    Classifier --> Validate[Validate selection]
    Validate --> Flow
    Flow --> Model[Model proposes answer or action]
    Model --> Gate[Permissions and validation]
    Gate --> Tools[Tools and checks]
    Tools --> Flow
    Flow --> Result[Done, incomplete, failed, or interrupted]
```

### Pictures

A model that sees is shown pictures: `read` of a picture file (PNG, JPEG, GIF,
WebP and what macOS's `sips` converts) shows it, and a picture a message names
by its path is shown with the message. `claude` and `codex` always see; an
endpoint's model does when its profile says `"vision": true`. A copy no longer
than 1568 px is kept under `.kleene/images/` and only such a copy is ever sent;
the last eight pictures of a conversation go with a request.

### An artist's work

`model3d`, `optimize`, `bake`, `render`, `texture`, `picture` and `unity` are workflows of their own, with one shape:
the model first records a **brief** (the files the work must leave and what
each must measure), makes them, and the harness, not the model, measures the
files against the brief. What fails goes back to the model with the measure;
what passes is shown to it (a model from four sides, a texture repeated, a
picture beside its source) to say whether it also looks right.

| Measured | By |
| --- | --- |
| A model's size in mm, triangles, closed surface, normals, UVs, applied scale, standing on the ground | Blender, with kleene's own script |
| A simplified model against the one it came from: its size, how much of its outline from four sides it keeps | Blender, both rendered alike |
| A model's materials, second UV layer, texture sizes, file weight | Blender and the file |
| A glTF file's tangents, Draco compression, the format of its pictures | the file's own JSON |
| A retopology's part of four-sided faces; a model for printing being watertight | Blender |
| A baked normal map: its pixels being directions (rays that missed are not) | its pixels |
| A render: something seen in it, lit, none of it the pink of a missing texture | its pixels |
| A video's size and length, and its frames showing something | `ffprobe`, `ffmpeg` |
| A Unity project: every asset with its `.meta`, nothing naming an asset that is not there | its files, without Unity |
| A picture's size, powers of two, transparency | its pixels |
| A texture repeating without a seam | the step and the colour shift where its edges meet |
| A cleaning changing only its part, or only inside a mask | the difference from the source |

The tools: `model_facts`, `model_views`, `model_bake` (a detailed model onto
a light one, or a model's own materials into pictures; named with the model
alone it bakes again as the last time), `model_render` (a still or a turn
around the model as a video; drafts by default), `unity_check`, `unity_run`
(Unity without its window, where it is installed: `tools.unity`), `blender` (a Python script of the
project, run without a window), `image_info`, `image_tile`, `image_compare`,
`image_edit` (resize, power of two, crop, offset, seamless, normal map, channels
packed into one file, a channel inverted),
`image_atlas`, `image_cutout` (macOS's own subject detection) and
`image_generate`. A file one of these tools writes over, and a .blend a script
is run in, is kept as it was (the last twelve versions): `asset_restore` puts
it back. Blender is found on the path, in `/Applications` (of several, the newest), or
where `tools.blender` says; its version is said with every measure. Pictures are generated by Codex's built-in generator
under your own login, or by a command of yours (`tools.imagegen`), run with
`KLEENE_PROMPT`, `KLEENE_OUTPUT` and `KLEENE_INPUTS` in its environment.

```sh
kleene run --flow model3d 'A shipping crate 1200 x 800 x 600 mm for Unity, under 2000 triangles: crate.glb'
kleene run --flow texture 'A seamless old plaster texture 1024 with its normal map'
kleene run --flow picture 'Cut the chair out of chair.png'
```

Unity is not run: a model is exported for it (glTF or FBX), not imported into a
project and checked there.

## Configuration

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
    "git": {"command": "git-mcp-server", "args": [], "env": {"GIT_TOKEN": "$GIT_TOKEN"}}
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
| Workflows | `<project>/.kleene/flows/`, then `~/.config/kleene/flows/` (the templates are written there at the first start) |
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

### MCP clients

Configure clients in either settings file. Tool names and argument schemas come
from the server, including all `tools/list` pages. A server is a program
kleene starts (`command`, `args`, `env`) or one that is running already (`url`,
`headers`: MCP over HTTP). `$NAME` in `args`, `env`, `url` and `headers` is
taken from kleene's own environment, so a token is named in the file and never
written in it. `{"off": true}` in the project's file turns off a server the
person's file names.

```json
{"mcp":{"git":{"command":"/path/to/your/git-mcp-server","args":[]}}}
```

The Git client must expose the operations you request and mark observational
tools with `readOnlyHint`. Other services use the same client mechanism. Kleene
has no Git CLI fallback for these service operations. PR review obtains its diff,
base/head identifiers and source through MCP; local diff inspection still reads
the local Git repository.

### Execution limits

There is no aggregate token-spending ceiling or whole-task/agent wall-clock
deadline. Context size and each response limit still respect the model window.
`--max-model-calls` (128 by default) bounds runaway work. `--tool-timeout` (120
seconds) bounds individual shell/MCP calls; `--check-timeout` (900 seconds) bounds
individual checks. All three accept positive values.

Repeated source ranges at the same revision do not count as progress. Discovery
hands off to review when it stops finding files, rather than repeatedly reading
the implementation. A timed-out mutation has unknown effect and must be
reconciled by reading service state before another write.

## Rust library

The core is in [`crates/kleene-core`](crates/kleene-core). To embed a local checkout:

```toml
[dependencies]
kleene-core = { path = "../kleene/crates/kleene-core" }
```

```rust
use kleene_core::{Config, Interrupt, Io, RunResult, Session};

fn review(config: Config, io: &mut dyn Io) -> RunResult {
    let mut session = Session::new(config, Vec::new());
    session.run("review", "Review the changes", io, &Interrupt::default())
}
```

The host supplies `Config` and handles `Io` events and permission requests.
`Session::with_parts` accepts a custom model, index, and tool providers.
See the [architecture guide](docs/architecture.md) and
[embedding reference](ARCHITECTURE.md#embedding).

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Workspace tests use scripted models and need no inference server. Model-backed
benchmarks are separate; see [bench/README.md](bench/README.md).
Contribution and validation guidance is in [CONTRIBUTING.md](CONTRIBUTING.md).

| Directory | Responsibility |
| --- | --- |
| `crates/kleene` | CLI, terminal, headless and JSON output |
| `crates/kleene-core` | Sessions, flows, model client, tools and verification |
| `crates/kleene-bench` | Benchmark runner and evaluation |
| `docs/` | Architecture guide and research notes |
| `bench/` | Benchmark suites and tooling |

## License

Licensed under the [Apache License, Version 2.0](LICENSE).

The name comes from the Kleene star: small steps repeated until a stopping
condition is met. The project was previously named `slm`.
