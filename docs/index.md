---
title: Kleene — a coding agent in your terminal that also uses your browser
description: Kleene is a coding agent in your terminal that also uses your browser. It works with Claude Code, Codex or any OpenAI-compatible model, runs agents, skills and state-machine flows of your own, and is made for full-stack developers and 3D artists, with voice.
---

# Kleene

**A coding agent in your terminal that also uses your browser.** It works with **Claude Code, Codex or any
OpenAI-compatible model**, runs **agents, skills and state-machine flows of your own**, and is made for
**full-stack developers and 3D artists**. You can talk to it, too.

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Rust](https://img.shields.io/badge/rust-1.98-orange.svg)](https://github.com/vsdudakov/kleene/blob/main/rust-toolchain.toml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue.svg)](https://github.com/vsdudakov/kleene/blob/main/LICENSE)

Kleene is one agent in one loop: the model reads, runs, edits and checks with kleene's tools (the shell, the
files, your browser, Blender) until the work is done, and says what changed and how it was checked. Around it,
kleene keeps what matters to you: a gate every change and command passes, agents in the background, a memory,
each turn's files to go back to, and the tools of other programs over MCP. What you give it is yours: skills,
agents and flows, as files
([ADR 0016](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0016-skills-agents-and-flows-of-ones-own.md)).

<div class="kleene-term"><span class="k-accent">⎛ █ ▄▀ ⎞✱</span>  <span class="k-soft">kleene</span> <span class="k-dim">· claude:sonnet · auto</span>
<span class="k-accent">⎜ █▀▄  ⎟</span>   <span class="k-dim">~/projects/shop</span>
<span class="k-accent">⎝ ▀  ▀ ⎠</span>

<span class="k-user">› the total is wrong when a quantity is more than one</span>

<span class="k-accent">●</span> Shell  <span class="k-dim">cargo test -q pricing</span>   <span class="k-warn">fails, as reported</span>
<span class="k-accent">●</span> Read   <span class="k-dim">crates/domain/src/pricing.rs</span>
<span class="k-accent">●</span> Edit   <span class="k-dim">crates/domain/src/pricing.rs</span>
<span class="k-accent">●</span> Shell  <span class="k-dim">cargo test --workspace</span>   <span class="k-ok">passes</span>

  The total summed prices without multiplying by quantity. Fixed in
  <span class="k-soft">pricing.rs</span>; the failing test passes, and so does the rest.</div>

## What it is

- **Any model.** Claude Code or Codex with the plan you already have, or an API: OpenAI's, or your own server.
  `/model` picks one on a card, and the choice is kept. [Models →](guides/models.md)
- **Your browser.** It opens your app in your own Chrome, with your sign-ins, clicks through it, reads it and
  takes screenshots, in its own tab group. [Your browser →](guides/browser.md)
- **Agents, skills and flows of your own.** Claude Code's skills (`SKILL.md`) and subagents (`agents/<name>.md`)
  work as written. A flow (`.kleene/flows/<name>.toml`) is a state machine of yours: each step goes to an agent,
  and the next step follows from its report. [Working with kleene →](guides/using.md#skills)
- **Made for full-stack work.** Code, tests, the shell, the dev server and the browser in one loop; agents in the
  background (four at once), `/rewind` for each turn's files, a memory per project.
  [Quick start →](getting-started/quickstart.md)
- **Made for 3D artists.** Blender run and measured by kleene's own tools: models, textures, bakes, renders,
  pictures and Unity projects, each measured and looked at. [An artist's work →](guides/artist.md)
- **Hands-free.** Talk instead of typing, and hear the answer in a voice of your own, all on your computer.
  [Voice →](guides/voice.md)
- **Your rules.** Your `allow` and `deny` rules, your hooks, and the mode (manual, accept edits, plan, auto, as in Claude Code). A
  folder is used only once you trust it. [Configuration →](guides/configuration.md)
- **Embeddable.** The agent core is a Rust library. [Rust library →](guides/embedding.md)

## Set it up

1. **Install**: download for [macOS, Windows or Linux](https://github.com/vsdudakov/kleene/releases/latest), or
   `cargo install --git https://github.com/vsdudakov/kleene --locked kleene`.
2. **Start it in a project**: `cd your-project && kleene`. It asks whether you trust the folder, and which model
   to work with: Claude, Codex or OpenAI API.
3. **Connect Chrome**: `kleene browser install`, then Load unpacked in `chrome://extensions`.

[Installation and setup →](getting-started/installation.md) · [Quick start →](getting-started/quickstart.md)

## The name

The Kleene star: small steps repeated until the work is done.
