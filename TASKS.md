# Tasks

Updated 2026-12-17. What is open comes first; what is done is kept only for the core in use.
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
- [ ] 1.0.18's macOS build is made on a Mac (`packaging/macos/release.sh`): GitHub's Apple-silicon runner never took
  the release's own job (queued, then "not acquired" twice); the job was cancelled. The shortcuts panel's "? or esc
  to close" is in main, not in 1.0.18.
- [ ] The voice's keys (`/voice keys`, `voice_key_send`, `voice_key_drop`) tried by a person: macOS's press was never
  made in a test (no Accessibility), Windows's is tested in CI only by a posted message, Linux's presses are real
  (XTEST in Xvfb). Two kleene with the voice on at once: on macOS both hold the keys, which gets the press is unknown.
- [ ] A Russian Parakeet (`Maximilian228/Geode-STT-parakeet-uk-ru-en`, 5.84 against 7.79 on FLEURS ru by its author's
  30 phrases) and Vosk 0.54 (6.1 on Common Voice 12) against the current Parakeet on living Russian speech; the loader
  in `hear.rs` would need other files and a decoding loop. Not begun.

### Agent

- [ ] The Windows sandbox holds writes, and neither deleting, renaming and changes of permissions nor the network
  (2026-12-16): a write-restricted token is not asked about them. kleene says so at the start. To be held too, and
  tried by a person.
- [ ] A running command's log opened by a click, and an agent shown by a click on its row: tried in tmux only, not in
  the person's terminals. While there is something to click, the first turn of the wheel or drag goes to kleene, not
  the terminal: see whether that gets in the way.
- [ ] `web_search` through Chrome: tried to the end in the person's Chrome (2026-12-17), one profile. Not tried: several
  Chrome profiles; extension 0.1.3 (results read as they come, an engine that asks paused 5 min, a consent page told
  apart) against a real question whether a person is searching. Nor measured on the bench. The other ways of
  SearXNG's not taken yet: more engines (Startpage, Mojeek) asked in parallel and their results merged by score.
- [ ] `KLEENE_API_KEY` and `OPENAI_API_KEY` reach the commands the agent runs.
- [ ] The model is told to answer a message that came while it worked before it goes on, and reminded once when it
  does not (`agent.rs`): covered by tests, not by the bench, which sends no message during a turn.
- [ ] `unity_check`'s new findings tried on a real Unity project: they rest on Unity's documented format.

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
