---
title: Kleene — a terminal coding agent that runs state machines
description: Kleene is a terminal coding agent whose work is explicit state machines — workflows in TOML that are files of yours, chosen per request by the model. For local OpenAI-compatible models, Claude Code and Codex.
---

# Kleene

**A terminal agent for developers and 3D artists. It runs explicit state machines — workflows in TOML
that are files of yours, chosen for each request by the model — and you can talk to it by voice, so your
hands stay on your work.**

[![CI](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml/badge.svg)](https://github.com/vsdudakov/kleene/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/vsdudakov/kleene?include_prereleases&label=release)](https://github.com/vsdudakov/kleene/releases)
[![Rust](https://img.shields.io/badge/rust-1.98-orange.svg)](https://github.com/vsdudakov/kleene/blob/main/rust-toolchain.toml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue.svg)](https://github.com/vsdudakov/kleene/blob/main/LICENSE)

Most coding agents are one loop: the model calls tools until it says it is done. Kleene puts a
**state machine** between the model and the work. The model proposes; the engine decides which tools
a step may use, runs the checks, looks a change over, and says when the work is done, stuck or
failed. That is what makes a small local model usable for real changes, and a large one accountable.

<div class="kleene-term"><span class="k-accent">⎛ █ ▄▀ ⎞✱</span>  <span class="k-soft">kleene</span> <span class="k-dim">· claude:sonnet · auto</span>
<span class="k-accent">⎜ █▀▄  ⎟</span>   <span class="k-dim">~/projects/shop</span>
<span class="k-accent">⎝ ▀  ▀ ⎠</span>

<span class="k-user">› the total is wrong when a quantity is more than one</span>

<span class="k-dim">  Workflow: fix</span>
<span class="k-accent">●</span> Reproduce   <span class="k-dim">cargo test -q pricing</span>   <span class="k-warn">fails, as reported</span>
<span class="k-accent">●</span> Edit        <span class="k-dim">crates/domain/src/pricing.rs</span>
<span class="k-accent">●</span> Check       <span class="k-dim">cargo test --workspace</span>   <span class="k-ok">passes</span>
<span class="k-accent">●</span> Self-review <span class="k-ok">nothing found</span>

  The total summed prices without multiplying by quantity. Fixed in
  <span class="k-soft">pricing.rs</span>; the failing test passes, and so does the rest.</div>

## What it is

- **State machines, not a loop.** A workflow is a TOML file: model steps with the tools each may
  use, harness steps (context, checks, hygiene), and the rules between them.
  [Workflows →](guides/workflows.md)
- **The workflows are yours.** `kleene flows reset` writes them out to `~/.config/kleene/flows/` by category
  (`general`, `developer`, `artist`, `services`). Change one, delete one, add your own: no build.
- **One chooser above them.** The model reads your request and the workflows' descriptions and names
  one. When none fits, the request goes to the model as it was asked, with nothing of kleene's in
  between ([plain](guides/workflows.md#no-workflow-fits-plain)).
- **Any model.** A local OpenAI-compatible endpoint, Claude Code or Codex.
  [Models →](guides/models.md)
- **The harness measures, the model does not grade itself.** A fix ends on a passing check; a 3D
  model, a texture or a render is measured against its brief. [An artist's work →](guides/artist.md)
- **Hands-free.** Talk instead of typing: an artist keeps the pen and the mouse in Blender and says
  what is needed. It answers aloud in a voice of your own, made from a recording, all on your
  computer. [Voice →](guides/voice.md)
- **Embeddable.** The engine is a Rust library with replaceable models, tools and event consumers.
  [Rust library →](guides/embedding.md)

## Install

```sh
cargo install --git https://github.com/vsdudakov/kleene --locked kleene
cd /path/to/your/project
kleene --model claude
```

[Installation →](getting-started/installation.md) · [Quick start →](getting-started/quickstart.md)

## The workflows it comes with

| Category | Workflows |
| --- | --- |
| `developer` (a developer's work) | `fix`, `implement`, `review`, `spike`, `self-review` |
| `artist` (a 3D artist's work) | `model3d`, `optimize`, `bake`, `render`, `texture`, `picture`, `unity` |
| `services` | `git`, `service` (through MCP) |
| `general` | `chat`, `reply`, `explore`, `plain`, `aside` |

```sh
kleene flows          # what there is, by category, with what each is chosen for
kleene flows reset    # the templates, as they came
```

## The name

The Kleene star: small steps repeated until a stopping condition holds.
