# 0003: No workflows: the agent alone, and the artist's tools as an MCP server

Status: accepted
Date: 2026-12-14

## Context

kleene had workflows: a second core with its own state machines, served to the agent as MCP tools
(`flows__review`, `flows__fix`, …). An A/B on the bench (2026-12-14: `ab-all`, 49 tasks × 2 runs, inkling-2-mini,
`--parallel 4`, the same frozen build with the workflows' server and without it, in one paired session) showed no
measured help:

| | passed | p50 s |
| --- | --- | --- |
| without workflows | 86/98 (88%) | 91.6 |
| with workflows | 85/98 (87%) | 96.8 |

The difference is −1.0 pp, with a 95% interval of −7.1 to +5.1 pp (bootstrap over tasks). The agent called a
workflow in 6 of 52 runs, and only `review`; three of those six ran past 900 s. Keeping them cost a second core
with its own rules (a fix had to be made twice), a second process and MCP connection for every agent, and about
1.9 MB of code.

What the workflows were for is done elsewhere. The core's gate keeps publications safe (the person's rules,
refusals that hold for the turn, nobody-to-ask), and the rules that made reviews reliable are in the agent's
prompt.

## Decision

kleene is one agent loop with its tools, its gate, background agents and MCP servers. There are no built-in
workflows and no second engine.

- `/fix` and `/review` are messages to the agent in so many words.
- The artist's tools are a crate of their own, [`kleene-art`](../../crates/kleene-art), served by the program as
  `kleene art mcp` beside the browser (`art__…`; `KLEENE_NO_ART=1` leaves it out). They are Blender's tools and
  `guide`, the guides of each kind of work. The agent measures and looks at its work itself: a brief and a checker
  were tried and removed, after an A/B on `art` (32 tasks) of 20/32 with them against 19/32 without (−3.1 pp,
  95% interval −12.5 to +6.2), for a third fewer tokens.
- The agent's prompt says how an artist's work is done: the guide first, then the work, measured by the agent.
- The agent's prompt carries the rules of review:
  - "the changes" are what is uncommitted, else what the branch has over its base;
  - with none, the answer is that there is nothing to review;
  - a move of what others share (a cherry-pick to release branches, moved tags) is finished on the remote.

Implementation:
- [`crates/kleene-art/src/serve.rs`](../../crates/kleene-art/src/serve.rs)
- [`crates/kleene/src/settings.rs`](../../crates/kleene/src/settings.rs)
- [`crates/kleene-core/prompts/agent.md`](../../crates/kleene-core/prompts/agent.md)

## Consequences

- A behaviour is changed in one place.
- A capability comes as a tool or a rule of the prompt, measured on the bench, never as a second engine.
- The artist's work is not yet measured on this path: `artist` and `art_corners` need Blender and are to be run
  before it is called working. Until then the tools' tests pass and the way of working is the prompt's.
