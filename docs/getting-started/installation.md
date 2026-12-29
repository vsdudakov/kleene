---
title: Installation
description: Install kleene from source or from a release, and what it needs on macOS, Linux and Windows.
---

# Installation

## With your package manager

=== "macOS"

    ```sh
    brew install vsdudakov/tap/kleene
    ```

    Apple silicon. No Homebrew yet? [brew.sh](https://brew.sh).

=== "Ubuntu, Debian"

    ```sh
    curl -fsSL https://vsdudakov.github.io/packages/kleene.gpg | sudo tee /usr/share/keyrings/kleene.gpg > /dev/null
    echo "deb [signed-by=/usr/share/keyrings/kleene.gpg] https://vsdudakov.github.io/packages/deb stable main" \
      | sudo tee /etc/apt/sources.list.d/kleene.list
    sudo apt update && sudo apt install kleene
    ```

    Ubuntu 20.04, Debian 12 and later; x86-64 and arm64.

=== "RHEL, Rocky, Alma, Fedora"

    ```sh
    sudo curl -fsSLo /etc/yum.repos.d/kleene.repo https://vsdudakov.github.io/packages/rpm/kleene.repo
    sudo dnf install kleene
    ```

    RHEL, Rocky and Alma 8 and later, Fedora; x86-64 and arm64.

=== "Windows"

    ```powershell
    scoop bucket add kleene https://github.com/vsdudakov/scoop-bucket
    scoop install git kleene
    ```

    No Scoop yet? [scoop.sh](https://scoop.sh). Or run the `.msi` from the
    [release](https://github.com/vsdudakov/kleene/releases/latest): kleene goes to `Program Files\kleene`, on the PATH.

Updates come the same way: `brew upgrade`, `sudo apt upgrade`, `sudo dnf upgrade`, `scoop update kleene`; kleene says when a
newer version is out, and `/update` updates it the way it was installed, then starts the new kleene in the same chat (when something
is still at work it is left to finish: quit and start kleene again). The apt
and dnf packages and their indexes are signed by [kleene's key](https://vsdudakov.github.io/packages/kleene.asc).

## From a release

Each [release](https://github.com/vsdudakov/kleene/releases/latest) has, with its SHA-256 beside each file:

| System | File |
| --- | --- |
| macOS (Apple silicon) | `kleene-<version>-aarch64-apple-darwin.tar.gz` |
| Linux (x86-64, arm64) | `.deb`, `.rpm` and `kleene-<version>-<target>.tar.gz` |
| Windows (x86-64) | `.msi` and `.zip` |

The Linux builds need glibc 2.28 or newer. There is no build for Intel Macs: the voice's runtime (ONNX Runtime)
is not made for them any more.

!!! note "Windows: SmartScreen"
    The `.msi` is not signed: in *Windows protected your PC*, choose **More info → Run anyway**.

## From source

Needs Git and [Rust via rustup](https://rustup.rs/) (the toolchain is pinned in
[`rust-toolchain.toml`](https://github.com/vsdudakov/kleene/blob/main/rust-toolchain.toml)).

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
```

## What it needs

| System | Needs |
| --- | --- |
| macOS | Nothing more. The voice builds a small microphone app at its first start (Xcode's command line tools). |
| Linux | To build from source, the sound library's headers (`libasound2-dev`, `alsa-lib-devel`). |
| Windows | Git for Windows with its `sh` on the path: commands and checks run through `sh`. `busybox` for `--sandbox` (`scoop install busybox`). Windows is built, and of the tests only the sandbox's run there. |

And a model: an OpenAI-compatible server that streams chat completions and calls tools, or
[Claude Code](https://claude.com/claude-code) or [Codex](https://github.com/openai/codex) signed in.
See [Models](../guides/models.md).

Optional, by what you use:

| For | Install |
| --- | --- |
| The [voice](../guides/voice.md) | Nothing: `/voice` offers to download what it needs |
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
| **Claude** | [Claude Code](https://claude.com/claude-code) installed and signed in: `npm install -g @anthropic-ai/claude-code`, then `claude` once | Auto (the model each request needs), Default, Fable, Opus, Sonnet or Haiku |
| **Codex** | [Codex](https://github.com/openai/codex) installed and signed in: `npm install -g @openai/codex`, then `codex` once | Auto or Default |
| **Cursor** | Cursor Agent installed and signed in with `cursor-agent login` | Auto, Default or a specific model |
| **Local / API** | An API key, or a server of your own (vLLM, Ollama, LM Studio, llama.cpp, OpenRouter) | The endpoint (OpenAI's is filled in), the key, and a model from the endpoint's list |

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
| The [voice](../guides/voice.md) | `kleene --voice`: it offers to download what it needs |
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
| `extension/`, `extension-firefox/` | The extension for Chrome and for Firefox, written by `kleene browser install [firefox]` |
| `browser-token` | The secret your kleene and its extension prove themselves with; yours alone to read |
| `AGENTS.md`, `commands/`, `skills/`, `agents/`, `flows/`, `memory/` | Your instructions and your own commands, skills, agents, flows and memory, in every project |
| `voice.json`, `speech.toml` | The [voice](../guides/voice.md) and how it says words (`kleene voice reset` writes them out) |

A project's own state (sessions, memory, worktrees) is in `<project>/.kleene/`.
