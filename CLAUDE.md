# Working on kleene

kleene is a Claude Code / Codex-style agent in Rust, with voice: one agent, its tools, its gate, background
agents and MCP servers (ADR 0003). A capability comes as a tool or a rule of the prompt, measured on the bench;
never as a second engine. Quality and speed matter more than tokens or cost.

## Fix the cause, in kleene

- A symptom on the bench is a bug in kleene until shown otherwise. Fix kleene's logic; never hide it with a
  workaround in `kleene-bench`, a test, or an environment variable.
- Ask of every finding: would a person hit this using kleene? (Two kleene running at once on one machine, of the
  same or different versions, must not affect each other.) If yes, it is kleene's bug.
- Say a problem you see the moment you see it, with what it breaks — do not wait to be asked, and do not
  quietly work around it.

## Every function says what it is for

- Each function outside tests has a `///` comment: one short line of its intent and the limit that matters, no
  more. One that returns a `Result` has a `# Errors` section saying when it fails. A method that implements a
  trait is said by the trait's own comment.

## Before a commit

- `cargo fmt --all`, `cargo clippy -q --workspace --all-targets --locked -- -D warnings`,
  `cargo test -q --workspace --locked`: commit only when each exits 0. Check the exit code itself; never read it
  through a pipe (`| tail`, `| grep`) that hides it.
- Commit and push straight to `main`.

## Measuring

- A change of behaviour is accepted on the bench (`TASKS.md`, ADR 0004), against a reference at the same model,
  concurrency and conditions. A run where the two sides share any state measures nothing.
- Codex gates run at `--parallel 4`.
