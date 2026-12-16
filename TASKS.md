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

- [ ] Commands isolated by the system on Windows: the sandbox is macOS's and Linux's (`bwrap`); on Windows kleene says
  that it isolates nothing. The Linux test runs only where `bwrap` works (`KLEENE_TEST_SANDBOX=1` demands it): CI
  does not yet.
- [ ] `/rewind` puts back what a shell command changed: today only what kleene's own tools changed.
- [ ] Web search for models with none of their own: kleene's web tool only fetches a page.
- [ ] A stronger model after repeated failure: `auto` passes over a model that refuses, not one that fails at the work.
- [ ] Underdy over MCP, tried for real.
- [ ] The model is told to answer a message that came while it worked before it goes on (`agent.rs`): checked once
  by hand with a `sleep`, not on the bench, which sends no message during a turn.
- [ ] A reply cut off at the token limit ends the turn as done: `finish_reason` is kept (`model/stream.rs`) and read
  only when it is missing. Found by reading, not reproduced.
- [ ] `unity_check` calls every missing GUID a pink material, a texture's too; the type of a model reference is not
  checked (`kleene-art/src/unity.rs`). The guide asks for an outline kept, and no tool reports it (`gltf.rs` unused).

### More clients, beside Claude Code and Codex

From the clients' own documentation, read on 2026-12-16; none was run. kleene uses a client as a model only
(`crates/kleene-core/src/model/cli.rs`), so each must: turn its own tools off, take kleene's MCP server for one run,
stream its calls as JSON, and allow this use in its plan's terms. A client is accepted on `smoke` with no task lost.

- [ ] What a client is in one place: today `Cli::Claude` and `Cli::Codex` are matched in `cli.rs`, `live.rs`, `plan.rs`,
  `auto.rs` and the model picker. First, as every client below needs it.
- [ ] Grok Build (`grok`), which Cursor became: `-p`, `--output-format streaming-json`, `--tools`, `--effort`,
  `--system-prompt-override`. To find out: an MCP server for one run (the documentation names only
  `~/.grok/config.toml`), whether the stream has the tool calls, the terms. `cursor-agent` is now documented for cloud
  workers only.
- [ ] GitHub Copilot CLI (`copilot`): `-p`, `--output-format json`, `--available-tools`, `--additional-mcp-config`,
  `--effort`, `--no-custom-instructions`; or its SDK, which has a Rust crate. To find out: a system prompt of our own,
  the terms.
- [ ] Kimi: by the API key a Kimi Code plan gives for other tools, as an endpoint. Its terms: interactive use only (no
  scripted batches, so not the bench), and the client never disguised. Else Kimi Code CLI (`kimi -p`, `--output-format
  stream-json`, `--agent-file` with its own `tools` and prompt); the older `kimi-cli` is archived.
- [ ] Gemini: by a Gemini API key, as an endpoint. Not through Antigravity CLI (`agy`), which took the personal plans
  over from Gemini CLI: its terms forbid it as "a raw model proxy for an external agent loop", which is how kleene
  would use it. A Google AI Ultra plan works in "participating" apps: how does kleene become one?
- [ ] Qwen Code (`qwen`): `-p`, `--output-format stream-json`, `--system-prompt`, `--exclude-tools`. To find out: an MCP
  server for one run, the terms.
- [ ] Mistral Vibe (`vibe`): `--prompt`, `--output streaming`, `--enabled-tools`, `--system-prompt-file`, `--thinking`. To
  find out: an MCP server for one run, the terms.
- [ ] Factory Droid (`droid exec`): `--output-format stream-json`, `--only-tools`, `--reasoning-effort`; the system prompt
  is only added to. To find out: an MCP server for one run, the terms.
- [ ] GLM (Z.ai): its Coding Plan is for the tools Z.ai supports only, so ask for kleene to be one; its ordinary API is
  an endpoint.
- [ ] Looked at by name only: Kiro CLI, OpenCode, Amp, Auggie, Cline, Goose, Junie, Qoder. Which have a plan or models a
  person cannot reach through an endpoint?
- [ ] Claude Code's terms for this use: a person signed in to the unchanged program is allowed on a platform that hosts
  it, a third party sending requests through a plan "on behalf of their users" is not, and our own system prompt and
  tools are not spoken of ([legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)). Ask
  Anthropic.
- [ ] Read on 2026-12-16, to check before each client: Mistral Vibe's and Kiro's terms need a written permission or
  forbid it; Factory Droid's forbid benchmarking; Qwen's and GLM's coding plans forbid it, their APIs do not; Copilot
  has an SDK with our own system prompt, and no ban was found.

### Ideas, not begun

- [ ] Other agents as helpers, not as models: a tool that gives a task to an agent over the
  [Agent Client Protocol](https://agentclientprotocol.com/get-started/agents) and takes its report. One client of the
  protocol reaches Grok Build, Copilot, Kimi, Antigravity, Qwen Code, OpenCode and some forty more. Each works with its
  own tools, so kleene's gate must answer what it asks permission for.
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
