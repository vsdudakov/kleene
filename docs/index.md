---
title: Kleene — a coding agent in the terminal, with voice
description: Kleene is a coding agent in the terminal, as Claude Code and Codex are — one agent, its tools, a permission gate, background agents and MCP — for developers and 3D artists, with voice. For local OpenAI-compatible models, Claude Code and Codex.
---

# Kleene

**A coding agent in the terminal, for developers and 3D artists, as Claude Code and Codex are, and you can
talk to it by voice, so your hands stay on your work.**

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Rust](https://img.shields.io/badge/rust-1.98-orange.svg)](https://github.com/vsdudakov/kleene/blob/main/rust-toolchain.toml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue.svg)](https://github.com/vsdudakov/kleene/blob/main/LICENSE)

Kleene is one agent in one loop: the model reads, runs, edits and checks with kleene's tools until the work is
done. Around it, kleene keeps what matters to the person: a gate that every change and command passes, agents
that work in the background, a memory, each turn's files to go back to, and tools of other programs over MCP.
Kleene once ran its work as built-in state machines; an A/B on its bench showed they did not help, and the agent
alone is what it is now ([ADR 0014](https://github.com/vsdudakov/kleene/blob/main/docs/adr/0014-no-workflows-the-agent-alone.md)).
What you give it is yours: skills, agents and flows of your own, as files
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

- **One agent, as in Claude Code and Codex.** `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list,
  and agents of its own in the background (four at once). [Quick start →](getting-started/quickstart.md)
- **Skills, agents and flows of your own.** Claude Code's skills (`SKILL.md`) and subagents (`agents/<name>.md`)
  work as written: the agent reads a skill or gives work to an agent of yours when the work is one it is for, or
  when you name it (`/<skill>`, `@<agent>`). A flow (`.kleene/flows/<name>.toml`) is a state machine of yours that
  hands each step to an agent; only you run one (`/flow`). [Working with kleene →](guides/using.md#skills)
- **A folder you trust.** The first start in a folder asks whether you trust its files, as Claude Code does.
- **A gate you set.** Your `allow` and `deny` rules, your hooks, and the mode (ask, auto, plan, accept edits).
  A push or a post is asked about unless a rule of yours allows it; only your "no" or Esc stops a turn.
  [Configuration →](guides/configuration.md)
- **Any model.** A local OpenAI-compatible endpoint, Claude Code or Codex. [Models →](guides/models.md)
- **An artist's work, with Blender.** A 3D model, a texture or a render made, measured and looked at with
  kleene's own Blender tools. [An artist's work →](guides/artist.md)
- **Your browser and your services.** Your own Chrome, and your MCP servers. [MCP →](guides/mcp.md)
- **Hands-free.** Talk instead of typing: an artist keeps the pen and the mouse in Blender and says
  what is needed. It answers aloud in a voice of your own, made from a recording, all on your
  computer. [Voice →](guides/voice.md)
- **Embeddable.** The agent core is a Rust library with replaceable models and frontends.
  [Rust library →](guides/embedding.md)

## Install

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
cd /path/to/your/project
kleene --model claude
```

[Installation →](getting-started/installation.md) · [Quick start →](getting-started/quickstart.md)

## The name

The Kleene star: small steps repeated until the work is done.
