# 0014: No workflows: the agent alone, and the artist's tools as an MCP server

Status: accepted
Date: 2026-12-14

## Context

An earlier record (0013, in Git history) made kleene a simple agent core and put the workflows apart: the crate `kleene-flows` (the old core,
its state machines in TOML), served to the agent as MCP tools (`flows__review`, `flows__fix`, …). Each was to
stay only if an A/B on the bench showed that it helps.

The A/B was run on 2026-12-14: `ab-all`, 49 tasks × 2 runs, inkling-2-mini, `--parallel 4`, the same frozen
build with the workflows' server and without it (`kleene:flows=off`), in one paired session.

| | passed | p50 s |
| --- | --- | --- |
| without workflows | 86/98 (88%) | 91.6 |
| with workflows | 85/98 (87%) | 96.8 |

The difference is −1.0 pp, with a 95% interval of −7.1 to +5.1 pp (bootstrap over tasks): no measured help.
The agent called a workflow in 6 of 52 runs, and only `review`. Three of those six ran past 900 s:
- the review spent about 120 s choosing its files, then reviewed some 60 files at once on a shared model;
- where it answered well ("no changes to review", in 12 s), the agent did the review again by hand.

What the workflows were for is now done elsewhere. The core's gate keeps publications safe:
- the person's rules;
- refusals that hold for the turn;
- nobody-to-ask.

What made the old reviews reliable can be stated as rules of the agent's prompt:
- the scope of "the changes";
- "nothing to review";
- the remote finished for a cherry-pick.

The cost of keeping them was real:
- a second core with its own rules, where a fix had to be made twice (`git -C` past an allow rule);
- a second process and MCP connection for every agent;
- about 1.9 MB of code.

The artist's work (3D models, textures, pictures, bakes, renders, Unity) was also in `kleene-flows`. Its value
is not in the state machine but in its tools: measuring with Blender and the files themselves, and a brief
that the work is accepted on, measured by the harness and not judged by the model. It was not part of the A/B.

## Decision

- `kleene-flows` is removed. Gone with it:
  - `kleene flows list|reset|mcp`;
  - the workflows' slash commands (`/spike`, `/implement`, `/git`, `/service`, `/run`, and the artist's
    `/model3d` … `/unity`);
  - the `flow:` line of a person's command;
  - the bench's `flows=off`.
- `/fix` and `/review` stay, as messages to the agent in so many words.
- The artist's tools are a crate of their own, [`kleene-art`](../../crates/kleene-art), served by the program
  as `kleene art mcp` beside the browser (`art__…`; `KLEENE_NO_ART=1` leaves it out). They include:
  - `asset_brief`, which records what the work is accepted on;
  - `asset_check`, which measures the work against it, with pictures of the result. This is the harness's
    check, moved out of the old engine;
  - `guide`, the artist workflows' prompts kept as guides, one for each kind of work.
- The agent's prompt says how an artist's work is done: the guide, the brief, the work, then `asset_check`
  until every requirement holds.
- Later (2026-12-14): the brief went too. `asset_brief`, `asset_check` and the picture tools (`image_info`,
  `image_tile`, `image_compare`, `image_edit`, `image_atlas`) were removed after an A/B on `art` (32 tasks):
  20/32 with them, 19/32 without, −3.1 pp, 95% interval −12.5 to +6.2, for a third fewer tokens. The agent
  measures and looks at its work itself; Blender's tools stay.
- The agent's prompt carries what the workflows knew:
  - "the changes" are what is uncommitted, else what the branch has over its base;
  - with none, the answer is that there is nothing to review;
  - a move of what others share (a cherry-pick to release branches, moved tags) is finished on the remote.

Implementation:
- [`crates/kleene-art/src/serve.rs`](../../crates/kleene-art/src/serve.rs)
- [`crates/kleene/src/settings.rs`](../../crates/kleene/src/settings.rs)
- [`crates/kleene-core/prompts/agent.md`](../../crates/kleene-core/prompts/agent.md)

## Consequences

- kleene is one agent with its tools, its gate, background agents and MCP servers (its own and the person's).
  A behaviour is changed in one place.
- A capability comes back as a tool or a rule of the prompt, measured on the bench, never as a second engine.
- The artist's work is not yet measured on the new path: `artist` and `art_corners` need Blender and are to be
  run before it is called working. Until then, the tools are kept, their tests pass, and the way of working is
  the prompt's.
- Supersedes record 0013's "workflows come back one at a time", and with it records 0001, 0002, 0003, 0004, 0005,
  0007, 0008, 0010 and 0012, which described the workflows' engine. They are no longer kept here: Git history has
  them.
