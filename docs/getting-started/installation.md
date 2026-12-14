---
title: Installation
description: Install kleene from source or from a release, and what it needs on macOS, Linux and Windows.
---

# Installation

## From source

Needs Git and [Rust via rustup](https://rustup.rs/) (the toolchain is pinned in
[`rust-toolchain.toml`](https://github.com/vsdudakov/kleene/blob/main/rust-toolchain.toml)).

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
```

or from a checkout:

```sh
git clone https://github.com/vsdudakov/kleene.git
cd kleene
cargo install --path crates/kleene --locked
```

To update a checkout, then restart open sessions:

```sh
git pull --ff-only origin main
cargo install --path crates/kleene --locked --force
```

## From a release

Download from the [releases page](https://github.com/vsdudakov/kleene/releases):

| System | File | Then |
| --- | --- | --- |
| macOS (Apple silicon) | `kleene-<version>-aarch64-apple-darwin.dmg` | Open it and drag **Kleene** to **Applications**; open Kleene once |
| Windows | `kleene-<version>-x86_64-pc-windows-msvc.msi` | Run it: kleene goes to `Program Files\kleene`, on the PATH; open a new terminal |
| Ubuntu, Debian (x86-64, arm64) | `kleene_<version>_amd64.deb`, `kleene_<version>_arm64.deb` | `sudo apt install ./kleene_<version>_<arch>.deb` |
| Any Linux (x86-64, arm64) | `kleene-<version>-<target>.tar.gz` | Unpack it and put `kleene` on your path |

The Linux builds need glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 and later); on an older system,
build kleene from source. Windows also has a `.zip` of `kleene.exe`, to put on the path by hand. Each file has its SHA-256 beside it. There is
no build for Intel Macs: the voice's runtime (ONNX Runtime) is not made for them any more.

kleene works in a terminal. Opening **Kleene** on macOS opens Terminal, where `kleene` is ready: the first time it
puts it on your PATH (a link in `/usr/local/bin` to the program in the app, asking your password if that folder
needs it), and says so if another `kleene` comes first on your PATH. Then, in a terminal: `cd` to a project and
`kleene`.

!!! note "macOS: an unidentified developer"
    kleene is not signed with an Apple developer certificate, so the first time you open Kleene macOS says
    *“Kleene” Not Opened*: choose **Done** (not *Move to Trash*), then in
    *System Settings → Privacy & Security*, at the bottom, **Open Anyway** beside “Kleene” was blocked, and open
    Kleene again. (macOS 15 and later no longer let right-click → Open past this.) Or, in a terminal:
    `xattr -dr com.apple.quarantine /Applications/Kleene.app`.

!!! note "Windows: SmartScreen"
    The installer is not signed either: in *Windows protected your PC*, choose **More info → Run anyway**.

## What it needs

| System | Needs |
| --- | --- |
| macOS | Nothing more. The voice builds a small microphone app at its first start (Xcode's command line tools). |
| Linux | The sound library's headers to build (`libasound2-dev`); `espeak-ng` for the system voice. |
| Windows | Git for Windows with its `sh` on the path: commands and checks run through `sh`. Windows is built, not tested. |

And a model: an OpenAI-compatible server that streams chat completions and calls tools, or
[Claude Code](https://claude.com/claude-code) or [Codex](https://github.com/openai/codex) signed in.
See [Models](../guides/models.md).

Optional, by what you use:

| For | Install |
| --- | --- |
| The [voice](../guides/voice.md) | whisper.cpp's `whisper-server` and its `ggml-large-v3-turbo.bin` model |
| [3D work](../guides/artist.md) | Blender; `ffmpeg` for videos |

## Setting it up

### 1. The first start

```sh
cd /path/to/your/project
kleene
```

kleene asks two things, each on one card (↑↓ to choose, ⏎ to confirm):

**Do you trust this folder?** kleene will read the files there and use what the project sets up: its settings,
hooks, MCP servers and commands. The answer is kept for the folder (the Git repository's root, and everything in
it). `kleene run` never asks.

**Which model should do the work?**

| Choice | You need | Then |
| --- | --- | --- |
| **Claude** | [Claude Code](https://claude.com/claude-code) installed and signed in: `npm install -g @anthropic-ai/claude-code`, then `claude` once | Default, Opus, Sonnet or Haiku |
| **Codex** | [Codex](https://github.com/openai/codex) installed and signed in: `npm install -g @openai/codex`, then `codex` once | — |
| **OpenAI API** | An API key, or a server of your own (vLLM, Ollama, LM Studio, llama.cpp, OpenRouter) | The endpoint (OpenAI's is filled in), the key, and a model from the endpoint's list |

The choice is kept for the next start in `~/.config/kleene/settings.json` (`model`, `base_url`). The key goes to
`~/.config/kleene/keys.json`, readable only by you, and is sent only to the endpoint it was entered for.
`/model` (or Alt+P) changes the model at any time. Esc on the card starts with Codex and asks again next time.
See [Models](../guides/models.md).

### 2. Your browser

```sh
kleene browser install
```

Then, once, in Chrome: `chrome://extensions` → **Developer mode** → **Load unpacked** → the folder it printed
(`~/.config/kleene/extension`). See [Your browser](../guides/browser.md).

### 3. Optional

| For | Do |
| --- | --- |
| The [voice](../guides/voice.md) | Install whisper.cpp's `whisper-server` and its `ggml-large-v3-turbo.bin` model; then `kleene --voice` |
| [3D work](../guides/artist.md) | Install Blender (and `ffmpeg` for videos) |
| [Your services](../guides/mcp.md) | Name your MCP servers in `settings.json` |
| Your own [skills, agents and flows](../guides/using.md#skills) | Files in `.kleene/skills/`, `.kleene/agents/`, `.kleene/flows/` |

## Where kleene keeps things

Yours, in `~/.config/kleene/` (`KLEENE_CONFIG_DIR` names another folder):

| File | What it is |
| --- | --- |
| `settings.json` | Your settings: the model, rules, hooks, MCP servers ([Configuration](../guides/configuration.md)) |
| `keys.json` | API keys, each under its endpoint |
| `trusted.json` | The folders you trust |
| `extension/` | The Chrome extension, written by `kleene browser install` |
| `AGENTS.md`, `commands/`, `skills/`, `agents/`, `flows/`, `memory/` | Your instructions and your own commands, skills, agents, flows and memory, in every project |
| `voice.json`, `speech.toml` | The [voice](../guides/voice.md) and how it says words (`kleene voice reset` writes them out) |

A project's own state (sessions, memory, worktrees) is in `<project>/.kleene/`.
