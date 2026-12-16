# Tasks

Updated 2026-12-15. What is open comes first; what is done is kept only for the core in use.
The lists of the old core (ADR 0012's stages, the workflows, the review harness) went with it and are in Git history.

## Open

Checked against the code on 2026-12-15.

### Measure

- [ ] `claude:auto` and `codex:auto` against the agents' defaults on `dev`: is hard work judged hard enough?
- [ ] kleene against OpenCode on `dev`, on the local model: passes, time, tokens.
- [ ] The artist's work on the new path: `art`, kleene against OpenCode (it needs Blender).
- [ ] The same tasks dictated (with the voice's note) and typed: the same results.

### Voice

- [ ] The recognition tried on living speech: it was chosen on 56 phrases said by two synthetic voices (ADR 0019).
- [ ] The terms put right (`voices/terms.toml`) tried on living speech: on synthetic voices 58 of 93 in phrases held
  out, 5 of 93 without it.
- [ ] The tune of a Russian question for a yes or a no: it goes up in 10 of 16. A print made from asking speech did not
  help (17 of 48 on a first try, 18 with the usual one); next, the pitch of the last stressed syllable raised in the
  sound itself.
- [ ] Windows's own recognition for `/voice system`: Parakeet hears there now.

### Agent

- [ ] The `after_edit` and `turn_end` hooks run again: since the new core (ADR 0013) they are read from the settings
  and never run; only `before_tool` is.
- [ ] Commands isolated by the system on Linux and Windows: the sandbox is macOS's only, and `--sandbox` elsewhere
  runs them as they are without saying so.
- [ ] `/rewind` puts back what a shell command changed: today only what kleene's own tools changed.
- [ ] Web search for models with none of their own: kleene's web tool only fetches a page.
- [ ] A stronger model after repeated failure: `auto` passes over a model that refuses, not one that fails at the work.
- [ ] Underdy over MCP, tried for real.

### Ideas, not begun

- [ ] The computer as a tool, as the browser is: an MCP server of kleene's own (`kleene computer mcp`) that sees a
  window and works its mouse and keyboard. First the window's tree of elements (the Accessibility API on macOS, UI
  Automation on Windows, AT-SPI on Linux), a screenshot only where there is none. A permission for each program,
  a sign on the screen while it works, and Esc that stops at once: the cursor is the person's too. Begin with macOS
  and one program.
- [ ] Sight for the artist through it: the viewport of Blender, Unity and other 3D programs as the person sees it,
  beside what their scripts render, and tools with no script of their own worked by hand. Accepted on `art`.

## Done: the agent alone (ADR 0013, ADR 0014)

Added 2026-12-14. Design: [ADR 0013](docs/adr/0013-a-simple-agent-core-and-workflows-apart.md),
[ADR 0014](docs/adr/0014-no-workflows-the-agent-alone.md). kleene is one agent loop (`crates/kleene-core`) with
its tools, its gate, background agents (four at once) and MCP servers: its own (`kleene browser mcp`,
`kleene art mcp`) and the person's. Each commit changes one behaviour. A bug fix first adds the failing request
to the corpus. A capability comes back as a tool or a rule of the prompt, accepted on the bench, never as a
second engine.

- [x] The new core (ADR 0013): one agent loop, kleene's tools, the gate (rules, hooks, modes; a rule, a hook or
  nobody to ask refuses the step and not the turn), an MCP client that answers elicitation. The program, its
  terminal, `kleene run` and the bench's runner are on it.
- [x] What the old program had is back on the new core: memory, `/rewind`, the person's own commands, Ctrl+B,
  the voice's aside, a server's question answered in words. `KLEENE_CONFIG_DIR` names kleene's folder; the bench
  gives each run an empty one, a git config of its own, and hides its start ref from the agent.
- [x] A/B of the workflows (2026-12-14): `ab-all`, 49 tasks × 2 runs, inkling-2-mini, `--parallel 4`, one frozen
  build with the workflows' MCP server and without it, in one paired session. Without: 86/98, p50 91.6 s; with:
  85/98, p50 96.8 s; −1.0 pp, 95% interval −7.1 to +5.1 pp. The agent called a workflow in 6 of 52 runs, only
  `review`, and three of those ran past 900 s. No measured help.
- [x] `kleene-flows` removed (ADR 0014), with `kleene flows`, the workflows' slash commands, the `flow:` line of
  a person's command, the settings `flows`, `choose_by_model` and `reviewer`, and the bench's `flows=off`. What
  the workflows knew is in the agent's prompt.
- [x] The artist's tools are `crates/kleene-art`, served as `kleene art mcp` (`art__…`).
- [x] The artist's tools without the brief and the picture tools (2026-12-14): `asset_brief`, `asset_check`,
  `image_info`, `image_tile`, `image_compare`, `image_edit` and `image_atlas` removed. On `art` (32 tasks,
  inkling-2-mini, pair at `--parallel 16`) with them 20/32, without 19/32, −3.1 pp, 95% interval −12.5 to +6.2;
  166K tokens a pass against 249K. Without the art server at all (12/16 against 13/16 on the 16 fast tasks)
  the model ran out of time on a Blender bake and an export; with only these seven gone it passed both.
- [x] The bench made small (ADR 0015): `run`, `pair` and `validate`; suites `smoke` (13), `dev` (97) and `art`
  (32), their tasks in `bench/tasks`; the gates of ADR 0012 (`protect`, `verdict`, `gate`, `pipeline-gate`), the
  reports and the tunnel script are gone. Every agent's runs are judged alike: a run the endpoint went away under is
  not measured, whichever agent it was.
- [x] The model is chosen by the request (ADR 0017): `claude:auto` and `codex:auto`, on `smoke` no task lost.
- [x] The voice is human, system or off, and hears with no server to install (ADR 0019).
- [x] Permission modes as in Claude Code (ADR 0018), and Esc that stops at once.

### Checking

| When | What | Time |
| --- | --- | --- |
| Every commit | `cargo test`, with the deterministic guarantee tests | minutes |
| Between two changes | `kleene-bench run smoke`, `--runs 1` | minutes |
| A change of behaviour | `kleene-bench pair dev --a kleene:binary=<reference> --b kleene:binary=<candidate> --runs 2` (or `--only` the tasks it concerns) | about an hour |

A change is accepted when no task is lost and the difference's interval is not below zero, at the same model and
`--parallel` (4: Codex did not hold 8, 2026-12-13).
