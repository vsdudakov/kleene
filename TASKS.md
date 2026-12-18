# Tasks

Updated 2026-12-17. What is open comes first; what is done is kept only for the core in use.
The lists of the old core (its stages, the workflows, the review harness) went with it and are in Git history.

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

### Voice mode in the input

Made (c51ecb8), tried with a living microphone and the keys by the person (2026-12-18), except what stays open below.
The layout switcher on the voice's text is not made.

- [x] While the voice listens (the listen key held or toggled), a red circle blinks at the bottom right of the
  input, so it is plain that the microphone is on.
- [x] The words heard while listening appear in the bottom input as they come, as if typed (the same may be fixed
  or improved where it falls short).
- [x] When the key is pressed again (or Enter), the text is sent to the chat as if Enter was pressed, and the red
  circle goes away.
- [x] Ctrl+Alt+Esc while listening: it erases the input (or the voice's text), nothing is sent, the circle goes away.
  The person may also erase it by hand.
- [x] All as in ordinary typing: the text only comes from the microphone instead of the keyboard, and the keyboard
  still works on it at the same time (the person can edit, delete, add).
- [ ] To study: the input's general logic of a layout switcher (Punto Switcher: text typed in the wrong layout is
  put right) works on the voice's text too, as on typed text. Later, grammar and spelling checks may be added to the
  input, the same for typed and for heard text.
- [x] The voice's hotkeys (Ctrl+Alt+Space to listen, Ctrl+Alt+Esc to erase) work only while the voice mode is on;
  with it off they are not taken from other programs.

### Agent

- [ ] The Windows sandbox holds writes, and neither deleting, renaming and changes of permissions nor the network
  (2026-12-16): a write-restricted token is not asked about them. kleene says so at the start. To be held too, and
  tried by a person.
- [ ] A running command's log opened by a click, and an agent shown by a click on its row: tried in tmux only, not in
  the person's terminals. While there is something to click, the first turn of the wheel or drag goes to kleene, not
  the terminal: see whether that gets in the way.
- [ ] The extension 0.3.0 (ADR 0020, 0021) tried by a person in their own Chrome: it was tried in a Chromium with a
  profile made for it (the proofs, two kleenes' tabs kept apart, a server with another secret, addresses with no
  scheme, the browser's own click, typing and keys, the console, the requests, a dialog, a screenshot of a tab
  behind another), not in a signed-in Chrome on real sites, nor on the bench. Firefox was not at hand at all: whether its background script stays awake under a call, whether it
  reaches `ws://127.0.0.1`, and `tabs.group` there are read from its documentation, not seen.
- [ ] Of the browser's review (2026-12-18), not made: refs that name another element after a navigation or on a
  cloned node; frames and shadow DOM not read; screenshots never removed from the temporary folder; a load that
  timed out said as loaded; a dialog always answered with OK, where the model might be asked.
- [ ] `web_search` through Chrome: tried to the end in the person's Chrome (2026-12-17), one profile. Not tried: several
  Chrome profiles; extension 0.1.3 (results read as they come, an engine that asks paused 5 min, a consent page told
  apart) against a real question whether a person is searching. Nor measured on the bench. The other ways of
  SearXNG's not taken yet: more engines (Startpage, Mojeek) asked in parallel and their results merged by score.
- [ ] The model is told to answer a message that came while it worked before it goes on, and reminded once when it
  does not (`agent.rs`): covered by tests, not by the bench, which sends no message during a turn.
- [ ] `unity_check`'s new findings tried on a real Unity project: they rest on Unity's documented format.

### Cursor as a model, beside Claude Code and Codex

- [x] `cursor`, `cursor:auto` (2026-12-17, cursor-agent 2026.12.15-99da7c2): a session a turn that holds its calls
  (`--force`; a call past 50 s ends the session, Cursor's limit is 60 s), its tools left out by
  `--allowed-tools mcp_tool_call` (marked internal by Cursor), kleene's server in its folder's `.cursor/mcp.json`.
  Pictures go by `--image` (hidden by Cursor) as it starts, and in a tool's result as MCP image blocks (tried live:
  `read` of a 64 px PNG and of a 447 KB one, one process, colors right). Accepted on `dev --runs 2`
  (20261217-194825, 07bf32b): `cursor:auto` 190/194, p50 40 s, p95 119 s, 127K tokens a pass; `cursor:default`
  189/194, p50 34 s, p95 92 s, 171K; +0.5 pp, 95% interval -2.1 to +3.1. A quarter fewer tokens, slower.
- [ ] `cursor:auto` slower than `cursor:default` on `dev` (p50 40 s against 34 s), though faster on `smoke`: find
  where the time goes (the judge's call, a model that refused).
- [ ] Image blocks in a tool's result for Claude Code too (`live.rs`, `serve_held`): tried live on `claude:haiku`, a
  magenta 64 px PNG named right in one process (before, text only: "I can't tell the color"). Still to do: accepted
  on the bench against the build without it; Codex not tried.

### Ideas, not begun

- [ ] The computer as a tool, as the browser is: an MCP server of kleene's own (`kleene computer mcp`) that sees a
  window and works its mouse and keyboard. First the window's tree of elements (the Accessibility API on macOS, UI
  Automation on Windows, AT-SPI on Linux), a screenshot only where there is none. A permission for each program,
  a sign on the screen while it works, and Esc that stops at once: the cursor is the person's too. Begin with macOS
  and one program.
- [ ] Sight for the artist: the viewport of Blender, Unity and other 3D programs as the person sees it, beside
  what their scripts render. Blender is done by an add-on of kleene's in it, not through the screen
  ([ADR 0022](docs/adr/0022-kleene-sees-and-works-in-the-open-blender.md): `kleene art install`, `blender_look`,
  `blender_live`), and so is Godot (`kleene art install godot`, `godot_look`, `godot_live`) and Unity (`kleene art install unity`,
  `unity_look`, `unity_live`); to do: tools with no script of their own,
  worked by hand through the computer tool above. Accepted on `art`.

## Done: the agent alone (ADR 0014)

Added 2026-12-14. Design:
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
