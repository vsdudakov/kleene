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

A tag `v*` is built for macOS (Apple silicon and Intel), Linux (x86-64 and arm64) and Windows
(x86-64) and published on the [releases page](https://github.com/vsdudakov/kleene/releases) with its
checksums. Unpack the archive and put `kleene` on your path.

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

## The first start

```sh
cd /path/to/your/project
kleene
```

The first start writes its templates out to `~/.config/kleene/`, and they are yours from then on:

| Written | What it is |
| --- | --- |
| `flows/` | The [workflows](../guides/workflows.md), by category, and their prompts |
| `voice.json`, `speech.toml` | The [voice](../guides/voice.md) and its rules of how words are said |

A project's own state (sessions, memory, logs) is kept in `<project>/.kleene/`.
