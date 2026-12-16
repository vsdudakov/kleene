# Tasks

Updated 2026-12-16. What is open comes first; what is done is kept only for the core in use.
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

- [ ] Ctrl+B, Ctrl+C and Ctrl+S as in Claude Code
  ([its keys](https://code.claude.com/docs/en/interactive-mode.md)). Ctrl+B sends the running command or agent to
  the background, and the turn goes on; today kleene sends the whole turn there. Ctrl+C interrupts what runs, and
  only with nothing running clears the input, then exits; today it clears typed text first. Ctrl+S stashes the prompt
  and brings it back, as it does already.
- [ ] A step that runs long says on its own line that Ctrl+B sends it to the background.
- [ ] Ctrl+X Ctrl+S (and Ctrl+Enter) sends a waiting message at once, as in Claude Code: a command or agent at work
  moves to the background and keeps running, and the model turns to the message in the same turn; a reply being
  written, or work that cannot move, is interrupted and the message goes next. The waiting message says so on its line.
- [ ] A message typed while the agent works, as in Claude Code: shown as waiting until the model starts on it, then
  answered with what will be done about it. The model is already told to (`agent.rs`); make sure it happens.
- [ ] Commands isolated by the system on Windows: the sandbox is macOS's and Linux's (`bwrap`); on Windows kleene says
  that it isolates nothing. The Linux test runs only where `bwrap` works (`KLEENE_TEST_SANDBOX=1` demands it): CI
  does not yet.
- [ ] `/rewind` puts back what a shell command changed: today only what kleene's own tools changed.
- [ ] Web search for models with none of their own: kleene's web tool only fetches a page.
- [ ] A stronger model after repeated failure: `auto` passes over a model that refuses, not one that fails at the work.
- [ ] The model is told to answer a message that came while it worked before it goes on (`agent.rs`): checked once
  by hand with a `sleep`, not on the bench, which sends no message during a turn.
- [ ] A reply cut off at the token limit ends the turn as done: `finish_reason` is kept (`model/stream.rs`) and read
  only when it is missing. Found by reading, not reproduced.
- [ ] `unity_check` calls every missing GUID a pink material, a texture's too; the type of a model reference is not
  checked (`kleene-art/src/unity.rs`). The guide asks for an outline kept, and no tool reports it (`gltf.rs` unused).

### Cursor as a model, beside Claude Code and Codex

- [ ] `cursor-agent`: kleene uses a client as a model only (`crates/kleene-core/src/model/cli.rs`), so it must turn its
  own tools off, take kleene's MCP server for one run, stream its calls as JSON, and allow this use in its terms. On
  2026-12-16 cursor.com/docs served Grok Build's pages and named `cursor-agent` for cloud workers only: first find out
  whether it can still be installed and run. Accepted on `smoke` with no task lost.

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

### Checking

| When | What | Time |
| --- | --- | --- |
| Every commit | `cargo test`, with the deterministic guarantee tests | minutes |
| Between two changes | `kleene-bench run smoke`, `--runs 1` | minutes |
| A change of behaviour | `kleene-bench pair dev --a kleene:binary=<reference> --b kleene:binary=<candidate> --runs 2` (or `--only` the tasks it concerns) | about an hour |

A change is accepted when no task is lost and the difference's interval is not below zero, at the same model and
`--parallel` (4: Codex did not hold 8, 2026-12-13).
