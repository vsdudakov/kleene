# Architecture

Start with the [architecture guide and flow diagrams](docs/architecture.md) for
the current request lifecycle, workflow catalog, reasoning policy, and completion
boundaries. This document contains the lower-level implementation reference.
The reasons behind the mechanisms are recorded in [architecture decisions](docs/adr/README.md).

`kleene` is a coding agent for small local models (Inkling 2 Mini on an
OpenAI-compatible endpoint). The harness does what a small model is slow or
unreliable at — running the check, finding the code, gathering context,
undoing a bad edit, deciding when to stop — and the model does one narrow
job per call. What happens in a run is a **flow**: states and rules in TOML,
compiled and checked before anything runs.

## Crates and layers

Three crates in one workspace: `kleene-core`, `kleene` and `kleene-bench` (benchmarks, see `bench/README.md`). Dependencies point down only.

```
kleene (binary)          CLI args, terminal UI, headless printers
  └─ kleene-core         no terminal, no environment
       agents         Agents: several sessions at once, a cap, a queue, statuses, transcripts
       leases         write leases: the whole repository or a set of files
       session        Session, Shared, spawn/Handle: one project, one model, the chat conversation
       engine         runs a flow: harness steps, model steps, person, handoff
       flow           flow format, compiler/validator, `when` expressions, facts
       tools          ToolProvider, ToolRegistry (offers, gate, routing), builtin provider
       code_index     ast-index in process (symbol, usages, implementations, outline, search)
       memory         markdown memory blocks on disk
       conversation   append-only history + tail compaction; only the last two search outputs
                      (search, matches, literals, usages, grep/rg/find) kept whole, older ones stubbed
       budget         token estimates, clipping tool results
       model          Model trait, HttpModel (chat/completions, SSE), stream parsing, a model's
                      profile (settings files' `models.<name>`: temperature, top_p, the effort
                      field and names, tool_choice, reply limit, reasoning replay; today's
                      values by default)
       process        the one place that spawns processes (timeout, interrupt, process group; the deadline holds while output drains, the group is stopped with TERM then KILL)
       events         Event / Command / Answer / RunResult (all serde)
       config         Config, Endpoint, Limits, Mode — everything passed in
```

- `kleene` depends on `kleene-core`; `kleene-core` never on `kleene`, and has no terminal
  dependency (no crossterm).
- The core reads no environment variable and no home directory: the binary
  builds one `Config` (`crates/kleene/src/settings.rs` is the only reader of
  `KLEENE_BASE_URL`, `KLEENE_MODEL` — or their names before the rename, `SLM_BASE_URL`, `SLM_MODEL` — and `HOME`) and passes it down. At start it moves `~/.config/slm` and `<project>/.slm` to their new names where only the old one exists, and says so once.
- Side effects sit at the edges behind small interfaces: HTTP behind `Model`,
  `ast-index` behind `CodeIndex`, the person behind `Io`, tools behind
  `ToolProvider`. The engine is tested with a scripted `Model` and a fake index
  (`crates/kleene-core/tests/flows.rs`).
- The UI only consumes `Event`s from a channel and sends `Command`s back
  (`Answer`, `SetMode`, `Cancel`, …).

### Binary modules

| module | owns |
|---|---|
| `main.rs` | clap: interactive, `fix`, `run`, `bench` |
| `settings.rs` | the `Config` from env and flags |
| `ui/` | the inline TUI: `live.rs` (redrawn bottom area), `frame.rs` (what it shows), `input.rs` (line editor, history), `slash.rs` (commands) |
| `render.rs` | an `Event` as finished scrollback lines (`⏺`, `⎿`, diffs, stats) |
| `markdown.rs` | markdown → styled lines (pulldown-cmark) |
| `text.rs`, `term.rs` | styled lines measured with unicode-width; ANSI output |
| `headless.rs` | `Printer` (styled lines) and `JsonLines` (one event per line) |

The TUI never uses the alternate screen: finished output is printed into
the normal scrollback and stays after exit; only the live area (running tool,
spinner or "waiting for your answer", input box or permission box, footer or
command list) is cleared and redrawn, inside a synchronized update. By
default the visible screen is cleared at start (not the scrollback), the
header goes to the top and the live area is anchored to the bottom rows;
output fills the screen above it and scrolls up into the scrollback, and a
resize re-anchors it. `kleene --inline` keeps the live area right after the
output instead. Printed text is word-wrapped (display-width aware, styles
kept) with a right margin of two, continuations hanging under their marker
(`⏺ `, `⎿  `, `• `, `1. `); only a word longer than a whole line is broken.
The accent is ultramarine (#4166F5 in truecolor, else 256-colour 63), one
function in `text::style`.

## An explicit chat turn

1. An explicit `chat` command sends `Command::Start { flow: "chat", task }`.
   Ordinary UI messages use `auto`: model classification precedes execution.
   Automatically selected chat is a tool-free answer from conversation.
2. The session's thread (`session::spawn`) runs the `chat` flow on the
   session's conversation (created once, so its system prompt — `chat.md`, the
   repo map and the memory blocks — stays byte-identical for the prefix cache).
3. `harness:context` resolves what the message names: existing paths (small
   files whole, big ones as an outline) and identifiers (backticked, CamelCase,
   snake_case, `foo()`) through `ast-index symbol`, attached in a `<context>`
   block, so the model does not spend turns finding them: each definition
   with its source (doc comments included, up to the next item). Where a
   message that asks for a change names no file, the three files whose words
   it uses most (BM25 over identifiers split at case changes and underscores; not for an operation such as git, a build or cleaning the tree,
   `harness/locate.rs`) are listed with their outlines. Memory lines that
   share words with the question are put next to it as `From memory:`.
4. `work` (a model state) makes one call with the state's tools. Its reply is
   streamed (`ModelProgress` drives the spinner); reasoning is emitted as one
   `Thought` and never replayed into the history; text is emitted as `Answer`.
5. Each tool call goes through the registry: the gate decides by the mode and
   the session's lasting yeses, else asks the person (`PermissionAsked` →
   `Command::Answer`); the provider runs it; the result is clipped to the
   budget. A repeated identical call is not run (`loop.detected`).
6. The rules pick the next state: tools were called → `work` again (effort
   `high` after a failing check run through `shell`); a plain answer →
   `done`; too many turns or loops → `stuck`. A message that asks for a
   change (it starts with a verb of changing: `task.changes`) climbs a
   ladder keyed on progress, not on repeated calls: four model calls without
   an edit → `harness:target` names where
   to edit (the files the message names, else the ones read last) and
   `edit_now` offers only `edit` and `write`, with the call required; an
   answer in words with nothing changed goes the same way; twelve calls
   without an edit end the run as `stuck`. The ladder is for code changes
   only: a request for an operation (`task.operation`: git, a build, a run,
   an install, cleaning the working tree, an update of a branch — in English
   or Russian — or work the model itself starts with a `git`/build command)
   makes progress by commands, so a successful command that is not
   read-only counts like an edit, its nudge after six calls points to the
   next command, and the shell is never taken away. An operation ends on the
   tree's state: when the model answers, `harness:git_state` shows `git
   status`, the last commit and how far it is from its upstream, once, and
   the model confirms or goes on. Once something was changed,
   six calls without another edit run the configured check (`verify`)
   instead, when one is given; without one they lead to the edit tools. After changes, when a check was
   given (`check.given`), `verify` runs it and a failure goes back to `work`;
   a change forgets what the last check said, so the run ends `done` only
   with a check passed after its last change (else, after three checks,
   `stuck`).
   When the message asks for tests (`task.tests`), `harness:mutants` then
   flips one comparison or operator in each function the message names and
   runs the check against each mutant in a copy of the project of its own
   (never in the project), and only in a file the gate would let the model
   edit without asking and that no `--protect` glob holds; a mutant the
   tests still pass goes back to the model once.
7. `RunFinished` carries the `RunResult`; the UI prints
   `✻ 5.8s · 2 model calls · 4.1K tokens sent`.

## `/fix` (and `kleene fix`)

The `fix` flow is the fix loop Kleene started from, as states:

```
check ──passes──▶ done   (passes & task.asked ──▶ reproduce: a task the check does not show)
  │fails
  ▼
gather ─▶ edit ──edit.applied──▶ recheck ──passes──▶ summary ─▶ done
          ▲  │ tools only / no edit (note)   │worse ──▶ rollback ─┐
          │  └──────────────▶ edit           │fails (effort high) │
          └──────────────────────────────────┴────────────────────┘
          turns ≥ 8 | loops ≥ 3 | stalls ≥ 3 ──▶ stuck
          since_edit ≥ 3 ──▶ target ──▶ edit_only (only `edit`, required)
```

- `harness:check` runs the check (`--check`, else detected: `Cargo.toml` →
  `cargo test -q`, `tsconfig.json` → `npx tsc --noEmit`, Python tests →
  `python3 -m pytest -q`). After a model edit it tells the model the result
  (and attaches the source of files the new output names that it has not seen).
- `harness:gather` builds the one user message: task, digest of the failing
  output, and the source — files the output names, the definitions those files
  call (`ast-index symbol`), and the check's entry point with what it imports.
  The entry point is followed from the check command: `node dist/check.js` →
  `src/check.ts` through the tsconfig's `outDir`/`rootDir`, then its relative
  imports (TS/JS), `import`/`from` (Python), `mod`/`use crate::` (Rust), three
  levels deep. That covers a failure that names no source file
  (`FAIL Tea: $12.5`). A task whose check already passes first gets a test
  that shows it (`reproduce`, `reproduce.md`): the check must then fail on an
  assertion, not a build or import error (`check.broken`); a test that builds
  wrong or passes is sent back, and after two tries the loop goes on without
  one. Files the task names come first; where neither the
  task nor the output names one, the files its words point to
  (`harness/locate.rs`) are shown whole.
- `edit` offers `edit`, `read`, `symbol`, `search`, `outline`. Edits to
  `--protect` globs are refused, and a shell command that is not read-only
  cannot go around that: the files the globs hold are put back after it
  (and files it created there removed), and the model is told. An existing test file may only grow: an
  edit is applied when every line of the file before is still there,
  unchanged and in order, in the file after (new tests, imports, cases);
  one that changes, moves or deletes a line is refused ("you may add tests
  to <file>, not change existing ones"); `write` may create a
  new test file (it weakens no test), and a file the run wrote stays its own
  to edit. An `old` that does not occur exactly but matches once line by line
  with the indentation ignored is applied, shifted to the file's indentation. Before the first change of a step
  the touched files are kept (the rollback point).
- `check.worse` compares the new failure with the one before the edit: a build
  that does not build is worse than failing tests, more failing lines worse
  than fewer. `harness:rollback` restores the files and tells the model.
- `harness:summarize` reports what changed (from the files, `+a -r`), and the
  model's `Summary:` line becomes the result's summary.

## Audits: "find all", "list every", "check everywhere"

The automatic classifier can choose `audit` for enumeration requests in any
language. Explicit `audit` bypasses classification. The model only says
how to search (`audit-plan.md`: `Search: literals` or `Search: matches
<regex>`, the globs, the calls whose strings are already handled, the
question for each candidate); `harness:audit` runs that search over the
whole project itself (`harness/candidates.rs`), cuts the candidates into
parts that fit the context, each with the lines around it, and has each part
judged by a model call of its own (`audit-judge.md`: `Finding: path:line —
what — why`), several at once (up to the agents' cap). The findings go into
the harness's own list, deduplicated — never into the conversation — and
progress shows as `Audit chunk k/n · N findings`. The whole audit has a
budget (`Limits.audit_calls`, `audit_tokens`); past it the remaining parts
are left and the report says so. The report call gets the list grouped by
file with counts, and writes the answer from it alone.

## `/review` (and `kleene review [--base B] [--check CMD]`)

The `review` flow: `harness:gather_diff` takes the uncommitted changes
(`git diff -U5 HEAD`), else the branch against its base (`… against <base>`
in the task, else `origin/HEAD`, else `main`), keeps the largest hunks that
fit the budget and lists what it left out; with a configured check it runs
the check first and adds its failures. `harness:gather_context` maps hunks to
the symbols they change (the file's outline) and adds each one's source and
where it is used. Added lines that are data — a table or map entry that
starts with a string (`("Send …", "…"),`, `"key": …`), a key in a
configuration file — have their key searched as exact text and where it is
used shown (or that the search found nothing outside the file), so a new
translation's English is seen in use without a `Need:` round. The `review` state is `read_only`: the gate refuses edits
and any command that is not read-only, whatever the mode. Analysis uses `max`
and produces a private draft. `harness:audit_review` then asks for a structured
report with `none`, challenging candidates against the source and discarding
retracted or unsupported claims. The harness checks each retained source line,
its visibility in context, and the required problem/scenario/fix fields. One
invalid report may be repaired. Only the accepted report becomes `Answer` and
the run's final `answer`; an unaccepted draft is never published as a result.
An empty accepted report says "No confirmed findings". These checks validate
citations and report structure, not a proof that the model found every defect.
When a finding depends on code not shown, the model
answers with `Need:` lines and `harness:fetch_needs` resolves each by kind:
a path (with a line range) is read; a plain name goes to the code index and,
when it defines nothing, to a text search; anything else (a quoted string, a
message, a table key) is searched as exact text (`harness/search.rs`: `git
grep -F` in a repository, a walk of the files otherwise). The answer says
which search ran, and something is called absent ("no match for this exact
text in tracked files") only when every search came up empty. Harness steps
build their message in the run's draft, which the next model call sends as
one user message.

## Agents

`agents::Agents` runs several sessions at once, each on its own thread
(`session::spawn`), all sharing one `session::Shared`: the model client, the
code index, memory (behind one lock) and the repo map, so every agent sends
the same stable prefix and the engine caches it once. At most
`Config.max_agents` (default 4, `--agents`) hold a place; more wait in a
queue and start as places free up. `poll()` returns every agent's events
tagged with its id, keeps each agent's transcript (to replay its view) and
its status: idle, queued, running, waiting for you, waiting for the write
lease, done, stuck, failed, cancelled.

A run that can change files (a flow with a model state offering a
changing tool, outside plan mode) first takes the repository's write lease
(`leases::Leases`, whole repository or a set of files); a second writing run
emits `Waiting` and gives its place up until the lease is free. Read-only runs
(review, plan mode) never wait. Agents are started by the person or the
harness. In chat the model may only ask for one: `start_agent` (task, flow
chat|review|fix, `read_only`) emits `AgentRequested`; a read-only one (a
read-only chat runs the `explore` flow, or a review) starts without a
question, one that may change files goes through the gate like a change
(refused in plan mode and read-only steps, asked in ask mode); the
supervisor (`Agents::poll`) starts or queues it under the cap, as a child of
the asking agent, and it shows in the tray. `agent_result(id)` reads how a
child it started ended (`AgentResultAsked`), nothing more.

In the UI the main conversation is one agent; `/bg <task>`, `/fix … &` and
`/review … &` start others in the background, Ctrl+B sends the running turn
to the background and opens a new main conversation. The tray under the
input box lists them (status glyph, name, time, calls, tokens; four rows,
then `+N more`), the main conversation first as row 0 (◆, idle / working /
waiting for you), the conversation in view in bold and marked `shown`;
Enter or its number (0–9) opens a row; messages typed while the conversation in
view works are listed above its input as `> text · queued`, go in order at the
next turn boundary (or right after an interruption with Esc), and ↑ on an
empty input takes the last one back to edit; an agent's view queues for that
agent; ↓ from an empty input focuses it, Enter opens an agent's view
(its transcript replayed under a `── agent: … ──` rule, then live), Esc goes
back to the main conversation, `x` cancels, 1–9 jump. A background agent's
question marks it ⏸ and says so in the footer; it is answered in its view.
`/agents` lists them.

## Daily-use features

- **Kept conversations** (`sessions.rs`): every chat turn rewrites
  `.kleene/sessions/<id>.jsonl`; `kleene -c`, `kleene -r` and `/resume` continue one
  under a freshly built system prompt, so the cached prefix matches.
- **Mentions**: `@path` completes from `git ls-files`; the context step
  resolves `@path` and `@Symbol` and attaches them before the model call.
- **`!command`** runs in the project without the model (`Command::Shell`); its
  output joins the next chat message.
- **`/rewind`** (or Esc Esc): each chat turn records the conversation's length
  and the files it changed as they were before (`RunResult.before`); going
  back restores those files, the conversation, or both.
- **Project instructions** (`instructions.rs`): `CLAUDE.md`/`AGENTS.md` from
  the user's config, the git root and down to the working directory, in the
  stable prefix within `Budget.instructions_chars`; a long file is condensed
  to its headings and section starts.
- **Saved permissions** (`rules.rs`): `allow`/`deny` rules in
  `~/.config/kleene/settings.json` and `.kleene/settings.json`, evaluated by the
  gate before the mode; deny wins; "don't ask again" writes the project rule.
- **Diagnostics** (`harness/diagnostics.rs`): a model state with
  `diagnostics = true` runs the edited file's fastest check after each edit
  (`cargo check -p`, `tsc -p`, `ruff`/`py_compile`) and joins only that file's
  errors to the edit's result.

## Extras

- **Custom commands** (`commands.rs`): `.kleene/commands/<name>.md` and
  `~/.config/kleene/commands/` are `/name`; the text is the task (`$ARGUMENTS`
  filled), an optional front block names the flow.
- **Hooks** (`hooks.rs`): command lists in the settings files run before a
  tool call (a failing hook blocks it), after an edit and at a turn's end.
- **Task list**: the `todo` tool keeps the model's checklist; the UI shows it
  above the input while the run works.
- **Background processes** (`tools/processes.rs`): `process_start`,
  `process_output`, `process_stop`; they live as long as the session.
- **Web** (`tools/web.rs`): `fetch` returns a page as text, only with `--web`.
- **Sandbox** (`sandbox.rs`, `--sandbox`): the model's shell commands run
  under `sandbox-exec` with writes limited to the project, temp and caches.
- **MCP** (`mcp/`): servers named in the settings files
  (`{"mcp": {"name": {"command": …, "args": […]}}}`) become tool providers
  whose tools are `<server>__<tool>`; `kleene mcp` serves the code index and
  memory over stdio.
- **Samples** (`engine/samples.rs`): a model state's `samples = N` (or
  `--samples N`) asks N answers at once from its second call on and keeps
  the first whose edits make the check pass (else the first that edits). The
  budget is adaptive: one answer first; a missed edit (its `old` not in the
  file) is answered with a fresh excerpt where it comes closest, not more
  answers; only an edit that applied and left the check failing brings the
  extra answers, each with another hypothesis (the cause is in the callers or
  callees; the change was right but not enough; the expectation was
  misread) and a different place to look. An
  answer is tried only when the gate would let each of its edits through
  without a question or a refusal (mode, rules, a unit's files, protected
  files), and then in a copy of the project of its own (`Config.scratch_dir`;
  the build and dependency folders linked), never in the project: nothing
  the person has not allowed is written or checked. The kept answer's edits
  then go through the gate like any call. Every sampled answer is a model
  call like any — counted in the run's stats, emitted as `model_usage` with
  its time, and kept in the run log (`candidate`) — so sampling's cost is
  measured; identical patches are tried once, and the tries run side by
  side (four at a time), their times in the log (`candidates_checked`). Each extra answer is told to look first at a
  different file (what the run read, then what the task's words point to),
  so the answers differ in where they edit. A rule may set
  `require_tool = true` to make the next answer call a tool.
- **Replies a small model almost gets right** (`model/repair.rs`): a reply
  cut off at its token limit is asked again once with twice the room; tool
  calls written as text (`<tool_call>{…}`, a JSON block) are taken as calls;
  arguments with raw newlines in strings, trailing commas or unclosed
  brackets are mended. None of it counts as a turn.
- **Run costs and records**: every model call emits `model_usage` (time to
  first token, prompt, cached and completion tokens), and the run log keeps
  each raw reply (`reply`: how it ended, its words, its calls). A run that
  ends `done` with its configured check passed after its last change keeps its trajectory (named by its content, so kept once; with its source) in
  `.kleene/trajectories/<run>.json` (messages and tool schemas, the chat
  format fine-tuning reads).

## Splitting into parallel units

The harness — never the model — decides whether a task splits, from
structure it can check (`split.rs`, pure; `harness:split` and
`harness:merge`):

- **review:** a diff of at least `split.review_lines` changed lines (300) is
  grouped by file: files whose added code calls a symbol another changed file
  defines stay in one group (ast-index, union–find). Each group is a
  read-only review unit (`Files: …` in its task); `harness:merge` joins the
  findings, one per `path:line`, bugs first.
- **fix:** the failing check's output is split per failing test (cargo's
  `---- test stdout ----` blocks, pytest's sections); each failure's files are
  those it names plus the files defining what they call. Failures with
  overlapping files are one unit. Each unit gets a narrowed check
  (`cargo test -q -- <tests>`, `pytest <file>::<test>`); a check that cannot be
  narrowed keeps the run sequential. After the units, the full check runs once
  more; if it still fails, the normal fix loop takes over.
- **work** (`/run work <task>`): the model first answers with a JSON plan
  (goals and the files each touches); the harness resolves the files (paths,
  else symbols through ast-index) and merges units that share a file or whose
  files call each other's code; a unit naming no file cannot be checked and
  is merged with the rest.

`split::decide` runs units in parallel only when there are two or more and
`(units − 1) × unit_secs` beats `overhead_secs`; the decision is one line
("Running 2 units in parallel: …" / "Kept sequential: the diff is small").
The engine emits `Delegated { id, units }` and waits for
`Answer::Results`; `Agents` starts a child agent per unit (shown under its
parent in the tray), each holding the write lease of its own files only, so
units with disjoint files write at the same time; an edit outside a unit's
files is refused. The parent gives its place up while it waits. Without a
supervisor (`kleene run --json`) the answer is not results and the run continues
sequentially. Units never split again. `--no-split` turns it off.

## Flows

Flows are looked up by name in `Config.flow_dirs` (the binary passes
`<repo>/.kleene/flows/` then `~/.config/kleene/flows/`), then the built-ins compiled
in (`crates/kleene-core/flows/fix.toml`, `chat.toml`). Prompt fragments are found
the same way (`crates/kleene-core/prompts/*.md` built in).

```toml
# ~/.config/kleene/flows/fix.toml — overrides the built-in fix flow
name = "fix"
system = "fix.md"            # the fragment that opens the system prompt
context = ["memory"]         # also: "repo_map"
start = "check"

[states.check]
step = "harness:check"       # harness:check|gather|context|rollback|summarize|gather_diff|gather_context|fetch_needs|split|merge|target|mutants

[states.edit]
step = "model"
tools = ["edit", "read", "symbol", "search"]   # what the registry offers here
prompt = "edit-tips.md"      # optional fragment, told once on first entry
effort = "medium"            # none|minimal|low|medium|high|xhigh|max; else Config.effort
max_tokens = 4096
budget = 24000               # context tokens for this state's requests
samples = 1                  # answers at once from the second call on; the first whose edits pass the check is kept
read_only = false            # true: the gate refuses edits and commands that may change something

[states.ask]
step = "person"              # asks and waits; sets person.answered|declined
ask = "Which test should pass?"

[states.escalate]
step = "handoff"             # v2 seam: v1 stops (stuck) and says so
to = "a stronger model"

[[rules]]                    # first rule from the state whose `when` holds wins
from = "check"
when = "check.passes"        # default "true"
to = "done"                  # a state, `done` or `stuck`

[[rules]]
from = "edit"
when = "model.called_tools & !edit.applied & turns < 8"
to = "edit"
effort = "high"              # override for the next model call
note = "Make the edit now."  # told to the model before the next model call
```

Compiling checks, and reports every problem at once: TOML shape (unknown keys
refused), unknown step kinds, harness names, tools and fragments; rules from or
to unknown states; `when` syntax and unknown facts; a missing start; states the
start cannot reach; states with no rule out; states with no path to `done` or
`stuck`.

### Facts

`when` is facts joined by `&`/`&&`, `|`/`||`, `!`, parentheses; a counter
compared with `< <= > >= == !=`; a bare counter is true above zero.

| fact | set by | lasts |
|---|---|---|
| `check.passes`, `check.fails` | `harness:check`; the configured check run word for word through `shell` (a check-like command only where none is configured) | until the next check or the next change (an applied edit or write, a command that is not read-only) |
| `check.worse` | `harness:check`: worse than before the last edit | until the next check or change |
| `check.unchanged` | `harness:check`: the same failing output again | until the next check or change |
| `edit.applied`, `edit.refused` | a model step's `edit`/`write` | the step |
| `model.called_tools`, `model.answered` | a model step | the step |
| `model.outcome:<word>` | a reply line `Outcome: <word>` | the step |
| `loop.detected` | a model step repeated an identical call | the step |
| `person.answered`, `person.declined` | a person step | the step |
| `diff.empty` | `harness:gather_diff`: nothing to review | the step |
| `shell.tests_failed` | a check-like `shell` command that is not the configured check failed | the step |
| `task.asked` | the run's task is more than "Make the check pass." | the run |
| `task.changes`, `task.tests` | the task starts with a verb of changing; and names tests | the run |
| `check.given` | a check command was given | the run |
| `mutants.ran`, `mutant.survived` | `harness:mutants`; a mutant the check passes | the run; the step |
| `tries` | visits of the current state | counter |
| `turns` | model calls in the run | counter |
| `edits`, `checks`, `loops` | applied edits, checks run, repeated calls | counters |
| `stalls` | consecutive unchanged failing checks | counter |
| `since_edit` | model calls since the last applied edit | counter |
| `true` | always | — |

A run also stops at `Limits.max_transitions` state changes whatever the rules say.

## Tools

`ToolProvider` lists `ToolSpec`s (name, label, description, JSON schema,
`Effect`, the argument shown in the title) and runs a call by name.
`ToolRegistry` merges providers, returns the schemas a state offers, and runs a
call: a tool outside the state's offer is refused, then the `Gate` decides
in one precedence, the first that applies winning: (1) restrictions — a
read-only step or plan mode refuses every change and every command that is
not read-only, a unit refuses changes outside its files; (2) a deny rule
refuses; (3) the mode lets through reading, read-only commands, everything in
auto and changes in accept-edits; (4) an allow rule, "allow all edits" or a
command allowed always lets it through; (5) the person is asked. An allow
rule only removes a question, never a restriction; protected files and the
sandbox are held by the tools after the gate. Then the provider runs it. The modes, cycled by Shift+Tab: ask → accept edits → auto
(nothing asks) → plan; `--auto` starts in auto. Time spent waiting for an
answer is left out of the run's elapsed time. Permissions live in the
registry's gate, never inside tools.

The built-in provider: `read` (a file over `whole_file_lines` returns its
outline and a hint to read a range; never more than `read_lines`), `edit`
(exact unique replace; with no `path`, the one shown file holding `old`
once), `write` (new files only), `shell` (timeout, interrupt, process group),
`symbol`, `usages`, `implementations`, `outline`, `search` (ast-index),
(a read-only shell command — every part of it, split on `&&`, `||`, `;`, `|` and line breaks,
a known reader such as grep/rg/cat/head/tail/wc/ls/find/file/stat/tree, `sed` without `-i`/`--in-place`/`-f` and with no `w`/`W`/`e` command or `s///w`/`e` flag, the
reading `git` and `cargo metadata|tree` subcommands or `ast-index`, with no
redirection into a file and no writing flag like `-exec`/`-delete`/`-o`, and
no substitution anywhere it would run: `$(…)`, `${…}` and backticks inside
double quotes as well as outside, `<(…)`, heredocs and here-strings, `$'…'`
or an escape outside quotes; single-quoted text is literal. What cannot be
proved to only read asks. It runs without asking: `tools::read_only`),
`memory_get`, `memory_set`, `memory_replace`; and the harness's own
searches, offered in chat and work instead of model-written regexes:
`literals` (string literals of the files some globs select, with path:line,
leaving out those inside named calls such as `t(…)` or `tr!(…)`, read with a
tokenizer that knows strings and comments per language) and `matches` (lines
matching a regex or exact text), both paged (`harness/candidates.rs`).

The tool list is part of the request prefix: model states that share one
conversation should offer the same tools, or each change of state costs the
prefix cache.

## Code index

`AstIndex::prepare` runs `ast-index update` (and `rebuild` when it says the
index is missing) on a background thread at session start; the prompt is
usable at once and a lookup waits until the index is ready. The harness
(gather, context, outlines) and the tools use the same `CodeIndex`.

## Memory

Blocks are markdown files: `human.md` and `persona.md` in
`~/.config/kleene/memory/`, `project.md` in `<repo>/.kleene/memory/` (add `.kleene/` to
the repository's `.gitignore`). Each has a character budget (2000, 2000,
4000). They are read once into the system prompt when a conversation starts —
last, right before the conversation, and still a stable prefix — and the chat
prompt opens with "answer from Memory when it holds the answer" and tells the
model to record
durable facts (commands, conventions, where things are). A change is on disk
at once and in the prompt from the next conversation. `/memory` shows them.
Nothing is written outside these two directories.

## Budgets

- `Budget.context_tokens` (default 24K) per request, `answer_tokens` kept for
  the reply; a state may set its own (`budget`, `max_tokens`).
- Tool results are clipped to `result_lines`/`result_chars` with
  `… N more lines, narrow with <how>`.
- Compaction: once the history passes 80% of the prompt budget, the oldest
  tool results (never the last four) become one-line stubs
  (`(earlier result of read({"path":…}) dropped …)`) until it is under 60%.
  The system prompt and every message before the first stub stay
  byte-identical; a stub is never rewritten again, so the cache breaks once
  per compaction.
- Reasoning is never replayed into the history.
- The repo map is the project's shape from its manifests — a Cargo
  workspace's members as `dir → package`, a package.json's name, workspaces
  and scripts, a pyproject's name and tests, the detected check — then the top
  level with file counts; at most 5,000 characters, read once per session and
  kept in the stable prefix.
- A message written in Russian gets `(Answer in Russian.)` next to it.

## Benchmarks (`crates/kleene-bench`)

A crate of its own, depending on the core only to run kleene in process. Agents
are `Runner`s (`runners/`: kleene in process with config overrides, kleene as its
release binary, OpenCode, Claude Code and Codex); suites are TOML
(`bench/suites/`, `suite.rs`); a task's project comes from an archive, a git
commit, or a generator (`bench/gen/make.py`) that also writes hidden grading
files beside the copy. `workspace.rs` prepares a fresh copy per run and judges
it from the copy (changes, fingerprints of protected files, hidden grading);
`exec.rs` runs the plan (shuffled by seed, N at once when asked) and keeps
records; `stats.rs` (Wilson, pass@k, quantiles, bootstrap), `summary.rs`
(aggregates, comparisons, the gate) and `report.rs` (markdown and one HTML
page) turn records into numbers. `bench/README.md` describes the suites and
the method.

## Run log and bench

Every event of a run is written with its time to
`<runs_dir>/<run id>.jsonl` (the binary uses `<repo>/.kleene/runs/`).

`kleene bench <dir> [--spec bench.toml] [--runs 3] [--flow fix]` copies each
task folder fresh per trial, runs the flow, and prints per-task passes, mean
time and model calls. `bench/bench-base.toml` describes the rust/py/ts
archive.

## Embedding

Underdy (or any embedder) drives the core without the terminal:

```rust
let config = kleene_core::Config { root, endpoint, effort, budget, limits, memory,
                                flow_dirs, runs_dir, check, protect, mode };
let session = kleene_core::Session::new(config, vec![/* extra ToolProviders */]);
let handle = kleene_core::spawn(session);
handle.send(Command::Start { flow: "fix".into(), task: "…".into() });
for event in handle.events.iter() {
    // forward as JSON: serde_json::to_string(&event)
    if let Event::PermissionAsked { id, .. } = &event { handle.send(Command::Answer { id: *id, answer: Answer::Yes }); }
    if let Event::RunFinished { result } = &event { println!("{}", result.report()); break; }
}
// handle.cancel() stops a run; handle.join() shuts the thread down and waits;
// dropping the handle cancels and lets the thread end without waiting.
```

Or synchronously: `session.run(flow, task, &mut my_io, &interrupt)` with an
`Io` of your own (emit, answer, mode). `Session::with_parts` takes a `Model`
and a `CodeIndex` of the caller's.

A run ends with a `RunResult` (status `done|stuck|cancelled|failed`, reason,
summary, files changed, stats); `report()` renders it ending with an
`Outcome: <word>` line. Before linking the library, a process can drive it:
`kleene run --flow <name> --json "<task>"` prints every event as a JSON line and
reads `{"type":"answer","id":N,"answer":{"type":"yes"}}` lines on stdin.

## Extending: MCP

Both directions are built (see Extras); they touch neither `engine`, `flow`
nor the UI:

- **An MCP client as a tool provider.** A `tools::mcp::McpProvider` would start
  a server over stdio (e.g. `underdy-server mcp`), map `tools/list` to
  `ToolSpec`s (effect from the tool's annotations: read-only → `Observe`,
  otherwise `Execute`; label = name), and `call` to `tools/call`. It is passed
  to `Session::new(config, vec![Box::new(provider)])`; flows name its tools in
  a state's `tools`, and the registry's gate applies to them like any other.
- **`kleene mcp`, a server.** A binary subcommand serving `code_index` and
  `memory` over stdio JSON-RPC: it would build a `Builtin` provider (or the
  `CodeIndex` and `MemoryStore` directly) and answer `tools/list` from
  `ToolProvider::specs` and `tools/call` from `ToolProvider::call`.

The harness keeps calling `CodeIndex` and `MemoryStore` in process; only the
model's tools go through providers.

## Seams for later

- `handoff` steps stop the run as `stuck` and say a stronger model is needed;
  a provider for another model would plug in as another `Model`.

## Subprocess catalogue and pipelines (approved design, staged implementation)

The experiment tests whether narrow subprocesses improve this model on Kleene
coding tasks. External results motivate the experiment, not its outcome. Compare
against the existing `fix` on identical development tasks before proceeding.
The Russian review record is `docs/design/subprocess-catalog-plan.md` (v4).

### Evidence and ports

A subprocess is a bounded state machine with named input ports and output
contracts for each outcome. Subprocess completion is not task success. A completed
verification may report failures. A review can succeed by finding bugs.

Artifacts have an ID, producer, scope, trust, snapshot and dependencies. Model
outputs are proposals. Only the harness publishes confirmed observations; this
confirms their provenance, not every semantic claim made by a model. Mandatory
ports bind explicit artifact IDs. A step returns its outcome and output bindings;
the engine validates them before making them available to successors. There is
no implicit lookup of the latest value by type during execution.

A `CheckSpec` pins a command, tests, configuration and helper inputs, identifies
the requirement and preserves its baseline. A `CheckRun` records the spec ID,
code snapshot, environment, outcome and diagnostic evidence. Runs are immutable
historical facts. Edits invalidate their applicability to current code, not their
truth about old code. Code edits preserve the spec; edits to the spec require
re-acceptance on the retained baseline. Successful repair compares the *same*
specification's failing baseline and passing final run.

Ports require current, baseline or explicitly named snapshots. Before execution,
validate type, scope, provenance and snapshot applicability. After execution,
validate outputs. A check whose input tree changes while it executes cannot
confirm that tree. Unknown dependencies conservatively mean the whole input tree.
Snapshots retain bytes and modes, including uncommitted inputs, and materialize
only into an empty workspace. Ignored configuration can be an input; build outputs
and logs are not. Environment/tool identities are separate. Unsupported input
kinds must fail explicitly. Sensitive snapshots stay local with restricted access.

Execution (completed/interrupted/could-not-start) and relevance
(uncertain/diagnostic-observed/requirement-matched) are independent. Compilation
failure is a target outcome for a build check, but can prevent a test check from
running. A successful model-written test alone does not prove the requirement.

### Catalogue and templates

| Area | Subprocesses | Responsibility |
|---|---|---|
| Understand | intake, clarify, explore, localize | Requirements, uncertainty, evidence-backed code locations |
| Checks | check-select, accept-check, reproduce, test-write | Propose, execute and accept a pinned check |
| Change | fix, refactor, bulk-edit, env-repair, docs | Patches; narrow environment recipes; docs only when required |
| Quality | verify, review, audit | Current checks, cited findings, exhaustive enumeration |
| Delivery | commit | Task-owned patch, exact verified tree, recoverable intent |
| Service | summarize, handoff, plan | Evidence-based output, transfer package, execution-free preview |

General git operations, PRs, conflict resolution, persistent memory updates and
broad API migrations remain deferred. Existing narrow git operations keep their
current entry points but must obey authority and invalidate affected evidence.

Initial templates:

- Existing failure: accept-check → localize → fix → verify → summarize.
- Missing reproducer: localize → reproduce → fix → verify → summarize.
- Feature: intake → localize → test-write → fix → verify → optional docs →
  affected verification → review → corrections → verification → summarize.
- Refactor: localize → refactor → verify → review → summarize.
- Tests: localize → test-write → verify → summarize, with mutation grading.
- Audit/review/question: audit/review/explore → summarize.

Loading checks required ports on every reachable path, outcome coverage, bounded
cycles, branch merge rules and a task success predicate. Runtime checks enforce
actual artifact bindings. Project templates can override versioned built-ins,
but cannot expand authority; display their selected origin.

Repair failures lower a hypothesis's priority, not permanently exclude its file.
Verification routes regressions to repair, environment failures to known recipes,
ambiguity to clarification and external blockers to needs-input. Review findings
first get a reproducer. Without one, finding repair needs an explicit resolved /
still-present / inconclusive reassessment with evidence; omission from a later
review is not resolution. All paths share a nonrenewable task budget and a
cross-subprocess no-progress counter. Duplicate evidence does not count as progress.

Task success for changes requires every mandatory current check to pass and no
unresolved blocking finding. Timeout, not-run and inconclusive are not success.
Partial audits list omissions and are not successful exhaustive audits.

### Isolation, effects and code boundaries

Start with one changing branch. Later branches share an immutable base, use
separate workspaces and build outputs, return patches and evidence, and merge
serially followed by aggregate verification. Merge conflicts and partial results
have explicit outcomes. ForEach need not create a model agent. Separate limits
control model requests, builds and writes.

One authority policy gates files, commands and remote operations. Auto mode is
not publication consent. Previously granted publication permission remains valid.
Commit intent records original HEAD, target ref, expected tree and task patch.
Recovery checks parent, tree and ref; concurrent ref movement is a conflict.
Construct the index from the task patch, reject overlapping foreign edits and
verify the actual commit inputs when they differ from the checked workspace.

Keep the existing engine. FlowSubprocess supplies the bounded TOML machine;
TaskState owns evidence; RunContext supplies services. Introduce traits and wrappers when they clarify responsibility, reduce coupling
or simplify extension, even with one implementation. LanguageAdapter is a facade over
small language capabilities. Candidate policies, locators, checks, workspace,
authority and event sinks remain separate responsibilities. No generic framework
rewrite precedes the first paired measurement.

### Delivery gates and evaluation

A0 records audit results and a contemporaneous development baseline (at least
three repetitions per task). P0 adds one sequential evidence-aware fix pipeline.
P1 adds test writing and classified recovery; P2 isolates branches and bulk edits;
P3 adds routing and the remaining initial templates; P4 adds recoverable commit;
P5 evaluates the frozen system on held-out tasks and external baselines.

P0 retains the following acceptance gates (on 2026-12-01 the user authorized P1–P5 implementation to proceed while P0 is improved): paired success difference estimate ≥ −2 pp,
lower 95% task-bootstrap bound ≥ −5 pp, false-done rate no worse, total tokens of
all runs per success ≤ 1.20× baseline, p50 ≤ 1.25× and p95 ≤ 1.40×, and all defined
interruption scenarios correct. Failed tasks and timeouts remain in time/cost
metrics. Replicates stay grouped by task; mismatched tasks/repetitions invalidate
the gate. No successes means no accepted cost estimate. Held-out data never tunes
these thresholds. Ablations and the original baseline accompany evaluation.

Implementation status is tracked in TASKS.md. The design above is a delivery
contract, not a claim that all catalogue entries already exist.

### Current integration boundary

The executable `fix-pipeline` is an opt-in sequential flow on the existing engine.
Its accepted check, check runs and locations are published through
`Checked<HarnessSubprocess<_>>`. `subprocess::machine::FlowSubprocess` provides the
bounded, typed-port TOML machine; it is not yet the session's top-level dispatcher.
This distinction matters: a compiling machine registry is not the complete task
catalog or an agent planner.

```mermaid
flowchart TD
  Session[Session and user interface] --> Engine[Existing flow engine]
  Engine --> Model[Model requests]
  Engine --> Tools[Tool execution and permission gate]
  Engine --> Analysis[Project analysis]
  Analysis --> Languages[LanguageAdapter registry]
  Tools --> Languages
  Engine --> Evidence[P0 evidence bridge]
  Evidence --> Checked[Checked subprocess publication]
  Checked --> State[TaskState and recoverable snapshots]
  FSM[Bounded FlowSubprocess FSM] --> Checked
```

Concrete language adapters live in separate modules. Shared lexical scanning,
import traversal and project metadata live below the engine. Adding an adapter
through `Config.languages` affects source selection, literals, command-to-source
mapping, diagnostics and the session's repository description. Unsupported
capabilities retain their explicit empty/default behavior; build discovery for a
language does not imply complete semantic support.

When the initial check passes but the requested behavior is missing, reproduction
may propose an additional command through `propose_check`. The proposal uses the
command permission gate and does not itself create confirmed evidence. The
harness runs the original check first, then the additional program with literal
`args`, under the configured sandbox. No shell interpolates the additional
arguments; the original obligation cannot disappear. A failing accepted check
pins both commands and its protected inputs for subsequent repairs. A malformed
reproducer is not pinned; a build/import failure may be relevant when the task
explicitly asks to repair that build/import. This routing hint does not upgrade
relevance to `RequirementMatched`.

Contract registration rejects duplicate ports, malformed names and empty outcome
sets. Harness outputs carry an explicit snapshot identity. The common publisher
validates the entire output set before publishing it, preserving baseline and
historical identities instead of relabelling them with the current snapshot.
The reproduction role is an explicit flow field; prompt filenames do not select
engine behavior. Model-call exhaustion still permits deterministic verification
of the final allowed edit; the wall-clock deadline remains global.

Source probes are prepared through `LanguageAdapter`: Python and JavaScript use
literal runtime arguments; Rust compiles a probe against one unambiguous built
library and runs it in a temporary directory. Preparation performs reads only;
the permission gate sees the prepared executable plan before it can run. The
original check remains mandatory. Compilation and execution share the deadline
and sandbox. Unsupported or ambiguous build layouts require an explicit command.


### P1 executable flows

`test-write` creates separate test modules and leaves all pre-existing files unchanged.
Language adapters identify test module names. This conservative first version does
not yet implement safe append to existing test files. Acceptance requires the
original check to pass, at least one harness-generated mutant, the configured
mutation score, and no inconclusive mutant executions. Compile errors, timeouts
and launcher failures do not count as killed mutants. Language adapters classify
executed-test failures: Node can report a throw inside a named test body before
its assertion returns. That may kill a mutant after the original tests passed,
but does not establish an assertion-based reproduction or requirement relevance.
Mutant diagnostics and outcomes are retained in the run journal.

`review-findings` returns structured, snapshot-bound findings with harness-checked
code citations. A citation establishes provenance, not correctness. `review-fix`
runs bounded review/reproduction/repair rounds under one model/time budget and
rechecks every retained specification at completion. Unreproducible findings may
use the bounded `fix-finding` stage; the parent still requires a fresh review and
all checks, and explicitly reports uncertain requirement relevance. Child task
completion events are scoped to the parent, so a child cannot prematurely complete
an agent in the UI. New untracked source files participate in review.
Range reads register file provenance just like whole-file reads. Review reserves
a bounded reporting state after inspection, offering only `report_findings`;
invalid or uncited findings still fail. Text tool-call normalization accepts
`arguments`, `parameters`, or `args` only for offered tools and executes them
through the existing schema, provenance and permission checks.

`test-write` uses its own system instructions and moves from bounded inspection
to a write-only decision state. The harness owns execution and mutation checks;
the model is not instructed to call unavailable shell or memory tools. Generated
behavior reproductions require assertion diagnostics before production repair;
unclassified runtime errors remain rejected proposals.

The dedicated test-writing development fixture is `test-write-dev`; its independent
grader preserves implementation bytes and checks a boundary mutant. Deterministic
integration tests cover parent obligation retention, stale verification, failed
mutant launch, and a complete review/repair cycle. These checks establish execution
invariants; they do not substitute for measured model quality.


### P2 isolated units

Delegated units carry the identity of their common input snapshot. A unit refuses
a changed baseline, materializes its own scratch directory, and returns a scoped
patch. The original tree stays unchanged until the parent publishes the patches.
Build products are private; Node dependencies are copied privately with internal
links retargeted. External dependency links and reusable Python virtual environments
are not supported by this first isolation implementation. Missing tooling remains
an environment failure, never a successful branch.

The parent checks branch outcomes, scopes, baselines, overlapping paths and write
permissions before publication. Conflicting patches are not partially applied.
An I/O failure reports partial publication explicitly. Every successful merge runs
the complete task check and the children’s retained specifications on the merged
tree. Branch evidence and patches are retained locally under `.kleene/branch-evidence`.
They are omitted from public JSON events. Cancelling a parent cancels its descendants.

The model/agent limit and changing-branch limit are independent. The latter defaults
to one, configurable with `--write-branches`; benchmark overrides use `writers=N`.
`workspace::foreach` also supports bounded deterministic work without agents, and
`workspace::bulk::prepare` creates checked per-file literal patches from cited findings.
The P3 task catalog routes explicit literal replacements to this bulk-edit API. The legacy `work` flow can already
plan, delegate isolated units, merge their patches and verify the combined result.


### P3 task catalog and optional subprocess adapters

`run --flow task` classifies a request, selects a versioned template and executes
it with `subprocess::machine::FlowSubprocess`. Deterministic English/Russian rules
handle recognized intents; ambiguous requests get one schema-bound `plan_task`
model proposal. The original requirement is retained. `task-plan` and plan mode
compile and describe the selected machine without implementation or check runs.
Every unresolved decision is asked separately; one answer cannot clear other
uncertainties.

Templates cover bugs, features, refactoring, test writing, audit, review, code
questions, narrow environment repair and explicit literal bulk replacement.
Each stage receives named `TaskSpec` and `Receipt` artifact IDs. The shared
`Subprocess` protocol checks contracts and snapshot validity; `runtime::Executor`
connects it to the session's existing implementation. Receipts retain every
accepted check. The host enforces required stages independently of project
TOML overrides, rejects changing stages in read-only tasks, and verifies the
complete obligation set before success. Features, refactors and bulk edits also
require a current review without unresolved bug findings.

Project overrides use `.kleene/flows/task-<kind>.toml` with the same machine schema.
The chosen path or built-in version is shown in events and plan output. One
shared budget caps a task at 64 model requests, 800K reserved tokens, 15 minutes
and 64 checked transitions; individual legacy stages retain their smaller
budgets. Invalid model planning replies still count toward usage. Private task
artifacts and bulk patches are journalled under `.kleene/tasks`. This is durable
evidence, **not yet automatic whole-FSM resume**.

`docs` restricts edits to documentation and runs only when requested by a feature
task. Its edits invalidate previous checks. `refactor` requires passing initial
and final behavior checks; a structural requirement must be included in the
configured check. Environment repair currently recognizes offline Cargo.lock
regeneration; it uses the command permission gate and configured sandbox.
Unknown infrastructure failures return a diagnosis for user input.

Bulk replacement currently requires explicit existing paths and a single-line
literal rule, for example `Replace 'old' with 'new' in a.py and b.py`. The harness
constructs snapshot-bound findings, prepares private per-file patches, runs
available language diagnostics, checks all permissions, and publishes serially.
Protected tests/check inputs cannot be rewritten. Aggregate verification and
review follow publication. General semantic API migrations remain deferred.

Adapters are registered explicitly through `Session::register_subprocess_adapter`.
An `Adapter` can wrap any catalog `Subprocess`; registration and routing require
exactly the same name, named ports, outcomes and payload schemas. All routes
use the checked protocol. The session settings may select registered backends:

```json
{"subprocess_backends": {"plan": "local", "review": "local"}}
```

Unspecified routes use `local`. Unknown subprocesses or unregistered adapters
fail before any model call or command. No external CLI adapter is registered,
spawned or enabled by default. A future Codex/Claude adapter must treat responses
as proposals and preserve host validation, permissions and budgets. The current
extension point does not grant an external process arbitrary execution rights.

The `task` catalog currently composes sequential subprocesses. The existing
`work` flow separately plans and delegates independent implementation units
through P2's isolated agents. Automatic decomposition of every feature request
into multiple catalog pipelines is not claimed by this first router.


The task planner separates essential user decisions (`uncertainties`) from
repository facts to inspect (`investigations`). Intake asks for the former;
implementation receives the latter as investigation questions alongside the
unchanged original requirement. Not seeing code or test results at planning time
is not, by itself, a reason to ask the user. English routing keywords match words,
not substrings such as `fix` inside `prefix`. Invalid planner proposals receive at most
one schema-repair request; both attempts count against the task budget and in
reported usage. A second invalid proposal stops before implementation. Requests
to reuse code with the same behavior route to refactoring, whose initial behavior
checks may already pass.



### P4 task-owned commits and authority

`task-commit` runs the same task catalog and then the contract-checked `commit`
subprocess. Ordinary `task` and project template overrides cannot authorize this
extra operation. The commit stage holds the workspace lease and respects commit
deny rules. Its message is the first line of the request; embedding applications
can pass an explicit message to `commit::Committer`.

The commit service builds a private index from the original HEAD and applies
only the task patch. Pre-existing changes to any owned file, including staged
changes, are rejected. Other staged and unstaged files stay untouched. The exact
prospective commit tree is materialized privately and every retained check is
executed there; a pass that depended on unrelated working-tree edits cannot be
transferred. A small secret preflight rejects recognizable private keys and AWS
access keys; this is not an exhaustive secret scanner.

Before publication, `.kleene/commits/<task>.json` records the original HEAD, target
branch, expected tree, patch digest, check specifications and index entries.
The commit object ID is durably recorded before a compare-and-swap reference
update. `recover-commit <task>` inspects actual parent/tree/reference state,
rechecks unpublished trees, and reconciles only owned index entries. A moved
reference, changed owned file/index entry or foreign index lock produces an
explicit conflict. Recovery never removes a foreign lock or repeats a published
commit. Index replacement compares the original index bytes under Git's lock;
unrelated staged entries are retained.

Tests inject interruption after intent save, object save, reference publication,
and index reconciliation. Each resumes to one published commit. These tests cover
those boundaries, not arbitrary whole-task FSM resume or every possible crash
inside Git/filesystem operations. A stale lock left by a process killed during
index writing requires explicit resolution; recovery refuses to delete it.

This implementation uses Git plumbing and does not run porcelain commit hooks.
Required validations must be included in the task check set. Existing repository
Git identity configuration is used; unborn repositories and detached HEADs are
rejected. The existing snapshot limitations for source symlinks/submodules also
apply to commit verification.

`authority::AuthorityPolicy` supplies common decisions for file, command and
publication operations. Local-only and explicitly granted session policies share
the same control-file protection. File tools cannot rewrite `.git`, `.kleene` or
legacy `.slm` control state. Recognized publication commands require a distinct
grant: `auto` and broad `Shell` allow rules do not grant publication. A specific
publication command rule, affirmative permission answer or the embedding API
`Session::grant_publication` can do so; deny rules still win. Project flows cannot
call that API. No push/PR implementation is added in this milestone.

Shell classification is conservative detection of known publishers, not a proof
of arbitrary program behavior. Opaque subprocess effects still depend on the
configured OS sandbox; Linux currently has no equivalent enforced sandbox in this
repository. This policy interface must also be used by future typed remote/MCP
operations, rather than treating successful local execution as publication consent.
