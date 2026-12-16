# 0003: Reasoning effort belongs to the stage

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-02

## Context

One effort level for an entire task either spends reasoning on routine planned
edits or gives too little reasoning to analysis. A footer showing only the user's
default conceals the setting actually sent to the model.

## Decision

Expose the native names `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, and
`max`. Send the selected name as `reasoning_effort`; do not silently map an
unsupported level to another. Explicit custom provider profiles remain a separate
opt-in mechanism. The configured server must support the chosen level.

An explicit transition override takes precedence over a model state's effort,
which takes precedence over the configured default. The current `work` flow plans
with `medium`, executes with `none`, and raises diagnosis to `high` after failure.
Review analysis uses `max`; report verification uses `high`, with `none` for a
bounded format repair. Other flows declare their policies in TOML.

Output-token and context budgets are separate limits. When analysis exhausts its
allowance, one bounded recovery can carry untrusted preliminary notes into a
concise response. An incomplete reply is never sufficient for completion.

`ModelStarted` carries the actual effort. The terminal tracks it per agent,
displays the viewed agent's setting, and restores the default after completion.

Implementation: [effort](../../crates/kleene-core/src/model/mod.rs),
[model steps](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/engine/model_step.rs),
[terminal state](../../crates/kleene/src/ui/app.rs).

## Consequences

Effort changes are visible and reproducible. A larger effort is not a guarantee
of better results: long reasoning can still exhaust its allowance or repeat
uncertainty. Quality and latency must be measured together, and library callers
must not assume every server implements every name identically.
