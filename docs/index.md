---
title: Kleene — one coding agent over Claude Code, Codex and local models
description: One coding agent over Claude Code, Codex and your own local models, with one memory. It picks the model and effort each request needs, works in your Chrome, runs skills, agents and state-machine flows of your own, and has voice and 3D tools (Blender, Unity).
---

# Kleene

**One coding agent over Claude Code, Codex and your own local models, with one memory and one history.** It picks the
model and effort each request needs, works in **your own Chrome**, runs **skills, agents and state-machine flows of
your own**, listens and speaks, and has tools for **3D artists**.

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

- **Claude and Codex, one memory.** Use the plans you already have. The conversation and the memory are kleene's: when
  one client is out of limit, `/model codex` goes on in the same conversation. [Models →](guides/models.md)
- **Auto model, auto effort.** Each request is judged first, and gets the model and effort it needs: a strong one only
  where it is hard. [How it chooses →](guides/models.md#claude-code-and-codex)
- **Your browser, with any model.** It opens your app in your own Chrome, with your sign-ins, clicks through it, reads
  it and takes screenshots, with Claude, Codex or a local model. [Your browser →](guides/browser.md)
- **Local models.** Any OpenAI-compatible server; the broken tool calls of small models are mended.
  [Your own model →](guides/models.md#your-own-model)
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

1. **Install**: `brew install vsdudakov/tap/kleene` (macOS, Linux), [apt, dnf or Scoop](getting-started/installation.md),
   or a download for [macOS, Windows or Linux](https://github.com/vsdudakov/kleene/releases/latest).
2. **Start it in a project**: `cd your-project && kleene`. It asks whether you trust the folder, and which model
   to work with: Claude, Codex or OpenAI API.
3. **Connect Chrome**: `kleene browser install`, then Load unpacked in `chrome://extensions`.

[Installation and setup →](getting-started/installation.md) · [Quick start →](getting-started/quickstart.md)

## The name

After the **Kleene star**, the `*` of regular expressions, named for the mathematician Stephen Cole Kleene: `a*` is
`a` repeated as many times as it takes. The agent works the same way: one small step (read, edit, run, check),
repeated until the work is done. Kleene also proved that regular expressions and finite state machines describe the
same things, and a [flow](guides/using.md#flows-of-your-own) here is a state machine of your own.
