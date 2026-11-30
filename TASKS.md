# Tasks

What slm still needs, in the order it is worked on. A task moves to **Done** with the commit that finished it.

## In progress

- [ ] **Automatic parallelism.** The harness decides whether a task splits into independent units and runs them as agents: review groups of a large diff, fix clusters of failures with disjoint files, chat units from a validated plan. Per-file write leases, `--worktrees` as the strict option, parallel only when the expected gain beats the planning and merge cost; the decision shown as one line. Bench: two independent failing modules, a large review diff, sequential vs parallel.

## Next: daily-use gaps against Claude Code

1. [ ] **Session resume.** Conversations kept in `.slm/sessions/<id>.jsonl`; `slm -c` continues the last, `slm -r` and `/resume` pick one. The prefix is rebuilt identically so the cache still hits.
2. [ ] **`@file` and `@symbol` mentions** with fuzzy autocomplete (git ls-files, ast-index symbols); the harness attaches what is mentioned before the model call.
3. [ ] **`!command`**: runs in the project without the model; command and trimmed output join the conversation.
4. [ ] **`/rewind`** (and Esc Esc on an empty input): a checkpoint per user turn; restore code, conversation or both; never touches files slm did not change.
5. [ ] **Project instructions**: `CLAUDE.md` and `AGENTS.md` from the repo root and the cwd's ancestors, plus `~/.config/slm/AGENTS.md`, in the stable prefix within a budget (long files by headings and section starts). Checked on Underdy's CLAUDE.md.
6. [ ] **Saved permissions**: `allow`/`deny` rules in `.slm/settings.json` and `~/.config/slm/settings.json` (`Shell(cargo test:*)`, `Edit(src/**)`, …); "don't ask again" writes an allow rule; deny wins; `/permissions` lists them.
7. [ ] **Diagnostics after edits** in every flow: the fastest check for the touched files (`cargo check -p`, `tsc --noEmit -p`, `ruff`/`pyright`), only their errors fed back, time-capped and skipped while one is running.

## Then: measure on a real repository, then optimise what it shows

Every number so far comes from three toy projects of 2–3 files. These come after the seven gaps above, in this order; 3–8 are ranked by what 1 and 2 show, not done blindly.

1. [ ] **A bench from a real large repository's history.** 10–20 tasks from Underdy's git history (150K+ lines): take a real fix commit, check out its parent with the fix reverted, give the task (the commit message or the failing test) and the narrow check its tests imply; pass = the check passes and the diff touches the same files. `slm bench` runs it; report pass rate, time, model calls, tokens, where context gathering missed. Keep the task list in the repo (`bench/underdy.toml`), with the repository path configurable.
2. [ ] **Prove the prefix cache hits.** Record time to first token and prompt tokens per model call in the run log; show cache hit/miss (engine-reported cached tokens if gr8 returns them, else TTFT against prompt size). Find what changes the prefix between calls (OpenCode's calls had ~0.7s TTFT where the recipe says 0.2–0.4s cached) and fix it.
3. [ ] **Several edit variants, choose by the check** (`samples = N`): N parallel variants (gr8 serves 24 sessions), keep the first whose edit passes; measure quality and time against N=1.
4. [ ] **Constrained output.** Check whether gr8 supports JSON-schema/grammar-constrained decoding or strict tool-call schemas; if so, constrain tool calls (an edit without a path cannot be produced); else validate and repair in the harness.
5. [ ] **Edit format chosen by measurement**: exact search/replace (today) vs rewriting a whole function/symbol (located through ast-index) vs a unified diff; per model, on the real-repo bench.
6. [ ] **Context ranking for large repos**: beyond errors, imports and calls — rank candidate files/symbols by keyword (BM25 over identifiers/paths) and, if it pays, local embeddings; within the budget.
7. [ ] **Repo map from the code index** (`ast-index map`, top modules and their key symbols) instead of directories with file counts (also listed under Seams).
8. [ ] **Handoff to a stronger model** when the flow ends stuck: pass the task, the gathered context and what was tried to a configured stronger provider, or to the person (also listed under Seams).

## Later

- [ ] **Sandbox for commands.** Claude Code and Codex isolate commands at the OS level; slm has only its own permission gate, the main risk with code it did not write. macOS `sandbox-exec` profile / Linux namespaces (bubblewrap or landlock), writes limited to the project and temp, network off unless allowed.
- [ ] **Hooks**: user commands before and after tool calls and at turn end (e.g. format after an edit), configured in settings, with their output shown and able to block a call.
- [ ] **Custom commands and skills** from markdown files (`.slm/commands/*.md`, `~/.config/slm/commands/`), e.g. `/commit`, `/deploy`, with arguments; a skill may name its flow.
- [ ] **MCP**: an `mcp` ToolProvider (stdio JSON-RPC client, e.g. `underdy-server mcp`) and `slm mcp` serving code_index and memory. The seam is in the core already.
- [ ] **Web**: fetch a page as text and search, as tools the registry can offer, off by default.
- [ ] **Background processes**: start a long-running command (a dev server), follow its output, stop it; output on request, not in every turn.
- [ ] **Task list on screen**: the model's plan as a checklist it ticks off, shown above the input, kept by the harness rather than in the answer text.

## Seams to fill

- [ ] **`samples = N`**: run N variants in parallel (gr8 serves 24 sessions) and keep the first whose edit passes the check. The field is read and validated; one sample runs today.
- [ ] **Handoff** to a stronger model or provider after repeated failure; today it stops as stuck and says so.
- [ ] **Repo map from the code index** (`ast-index map`) instead of top-level directories with file counts.
- [ ] **Checkpoints on disk** (`.slm/checkpoints/`) instead of in memory (lands with `/rewind`).

## Known issues

- The model sometimes reads a file already shown in its context (e.g. a compound `ls src && cat Cargo.toml`), wasting a turn.
- Ctrl+R affects only answers printed after it is pressed.
- Shift+Enter needs a terminal with the keyboard enhancement protocol; `\`+Enter, Alt+Enter and Ctrl+J always work.

## Later still: Underdy

- [ ] Run `slm-core` as a model engine for an Underdy skill run: first as a process (`slm run --json`), then linked as a library; Underdy's tools through the MCP provider; the run's report ending with `Outcome:`.
