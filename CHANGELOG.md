# Changelog

What changed for someone who uses kleene. Versions follow [semantic versioning](https://semver.org/).

## 1.0.50

- **A long command is no longer cut off after five minutes with Claude Code as the model.** A build, a test suite or an agent waited for longer than 300 seconds came back to the model as a failed call, and it ran the work again or asked about it step by step. The call now waits as long as the work takes.
- **Long conversations keep more with Claude Code, Codex and Cursor's agent.** Their context is 200,000 tokens and older messages are summarized at 150,000, where it was 120,000 and 60,000; a file is read up to 2,000 lines at once, not 120. A local model keeps the limits it had. `--context-tokens`, `compact_after_tokens` and `tool_output` still set your own.
- **A command's output keeps its end.** A long output is shown by its beginning and its end, with how the command exited, and the whole is kept in a file the result names. Before, only the beginning was shown and the exit status was lost.
- **The agent can start a command in the background itself**: a server, a watcher, a build of more than ten minutes. It has no time limit, and its end is waited for in one call. A command that timed out says how long it had and how to give it longer.
- **A check asked again is run again.** The same call made a third time was refused; now only when it was quick and said the same each time, so watching a build or a pull request's checks is not stopped.
- **The task list is reminded of less often**: after 12 replies with the list untouched, not after every 5 calls, and without a reply spent on the list alone.
- **A flow's command state may run long**, up to a day: `run = "gh pr checks --watch"` waits for the checks by itself. It was stopped after a minute and the run waited for you to say `again`.
- **A flow sees the files you have not added to Git yet.** A new file (a specification, a new source file) is copied into the flow's checkout with your other uncommitted changes; a checkout a run left unchanged is removed however the run ended.
- **`sort --o=out` and `file --co` are asked about**: they write a file and no longer pass as read-only.
- **An MCP server that stopped is started again before the next call**, not after one call that failed.
- **What the model said before you stopped it stays in the conversation** with Claude Code, Codex and Cursor's agent as the model.

## 1.0.49

- **`/update` starts the new kleene by itself**, in the same chat. Before, the new version was installed and the old one ran on until you quit. When something is still at work it is left to finish: quit and start kleene again.
- **The browser extension updates with kleene.** An updated kleene writes the extension anew the first time it uses the browser, and the extension loads itself again once no kleene waits for it. An extension from before this version cannot yet: press ↻ on its card once.
- **The bridges in Blender, Godot and Unity install and update themselves.** `blender_look`, `godot_look`, `unity_look` and the `_live` tools put the bridge in when it is missing and say the one thing left to you; a bridge of an older kleene is replaced at the start. `kleene art install` still works.
- **`blender_live` shows the viewport as it is after the change**, not as it was before, and a run that changed nothing no longer marks the file as not saved.
- **The artist's tools refuse what they cannot do instead of doing something else.** A size out of range in `resize` or `model_render`, an unknown `quality` or `view`, and `turn_seconds` with a still picture are errors that name the limit. A generated picture with no transparency is written without an alpha channel. A Godot 3 project is refused by the bridge's install.
- **An agent's keys are under the input.** `Agent 1 · Esc back to main · Ctrl+C stop` stands where main says `1 running · ↓ open`; a click on it goes back.
- **A command's quoted description loses its quotes**, as a skill's does: `description: "text"` in a file of `.kleene/commands`.
- **A chat resumed with flows that wait tells of them as an event**, `flows_waiting`, so `kleene run --json --resume` gets them too.

## 1.0.48

- **You can chat while a flow runs.** Enter sends your message to the main model, which answers while the flow goes on. A step's agent gets your text when it asked you a question, or when you write `#3 …` with its number.
- **↓ opens the one running agent at once**, without the list between; with several it opens the list. The line under the input says which: `↓ open` or `↓ list`.
- **An agent's view says how to leave it and how to stop it.** `Agent 1 · Esc back to main · Ctrl+C stop`, and the running line there reads `ctrl+c to stop`: Esc in an agent goes back, it never interrupted.

## 1.0.47

- **The task list is kept up sooner.** A model that works on without marking what is done is reminded after 5 calls instead of 15, so the list on screen no longer lags far behind the work.

## 1.0.46

- **A command is asked about when the shell would change it.** A word with `*`, `$` or `{` in a command such as `find` or `rg` could turn into an option that writes; it no longer passes as read-only. `rg --pre`, `git -c` and `sort --compress-program` ask too.
- **An allow rule covers only the command it names.** A rule no longer says yes to what a command runs inside itself (`$(…)`, a pipe, `;`), and a deny rule is checked against each part of a command.
- **Large files are read in parts.** A file over 2 MiB is read with `start` and `count` instead of being refused, and the read stops at once when you stop it.
- **Search stays in the project.** A link that leads outside the project is not followed by grep.
- **The Linux sandbox hides more of the machine.** The Docker, containerd and Podman sockets and the services under `/run/user` and `/run/dbus` are out of a command's reach; name lookup still works with the network on.
- **Background agents' MCP servers start in the agent's own folder**, and an art server there keeps the project's settings.
- **A chat that is closed lets go of everything.** Without a terminal, kleene waits for a background agent that is still working instead of stopping after half an hour.
- **Ctrl+C at a permission prompt stops the turn.** The layout fix leaves quoted words and everything after `--` as typed.
- **Voice says numbers as written.** `1,234` in English, dates and versions keep their marks; «потом» and «позже» are heard as “not now”.
- **The browser extension lets go of a tab you take out of kleene's group**, does not use a password as a label, and keeps `Shift+Enter` a new line.
- **A broken settings file is told at the start**, before anything runs by it.

## 1.0.45

- **An edit no longer writes over what you saved meanwhile.** kleene reads the file again just before writing and makes its change on the fresh text.
- **Two kleenes remember without losing a line.** Notes saved at the same moment from two chats both stay in memory.
- **`sort -o` asks first.** Written as `sort -oout` or `sort -uo out`, it passed as a read-only command and replaced the file without a question.
- **Fewer ways to hang.** A model's program that closed its output but kept running, one that stopped reading its input, a browser extension that stopped reading, and a half-made browser connection are each given seconds, not for ever. A question asked as the chat closes is answered “no” at once.
- **Ctrl+G keeps your prompt.** When the editor saves text kleene cannot read, the prompt stays and the saved file is kept; an `$EDITOR` path in quotes, with spaces, works.
- **MCP servers over HTTP are read whole.** An event sent in several `data:` lines is joined, and the server hears that kleene is ready before the first request.
- **Slow microphones are heard right.** A microphone below 16 kHz no longer gives sped-up speech.
- **Pasted pictures keep apart.** Each picture from the clipboard gets a file of its own.
- **Art tools.** Restoring an asset's oldest version works, and a texture's path with a Windows drive letter is read as a path.
- **A settings file with a broken `permissions` entry** gives an error in words when a rule is saved, and is left as it was.

## 1.0.44

- **A stuck Claude Code, Codex or Cursor no longer holds a turn for ever.** When the model's program says nothing for 15 minutes, kleene stops it and asks again; a background agent stuck this way gives its place back.
- **Stopping a request frees a local model at once.** On an `http://` endpoint the connection closes the moment you press Esc or write a follow-up, so the server drops the old prompt and takes the next one.
- **MCP servers hold up less.** A server has 30 seconds to start and 10 to connect before the chat begins without it, and the time you take to answer a server's question no longer counts against its call.
- **A background agent says when it has no branch of its own.** In a Git repository where no worktree could be made, it works carefully in the project's folder and tells you so in its report.
- **Shell commands return a little sooner.** A short command is seen as soon as it ends, and less of Git runs around each command and edit.

## 1.0.43

- **Tables in chat are drawn as tables.** Columns line up inside a frame, and long cells wrap to fit the terminal.
- **Better Russian stress in voice** for «полотни́щам», «на́ручи» and «ширины́».

## 1.0.42

- **Paused flows belong to their chat.** Reopen the original chat to see and continue its flows, or use `kleene run --resume <session>` in automation. Older project-wide runs can still be continued by run ID.

## 1.0.41

- **Start and stop voice dictation.** Say “start” to begin, “stop” to send, or “cancel” to discard. The Russian commands are «старт», «стоп» and «отмена».

## 1.0.40

- **Voice confirms “Start”.** Hear a short acknowledgement in Russian or English when a request is sent. Updated Russian stress for «края́» and «переразме́чу».

- **Start in chat even with paused flows.** Use `/flow` to continue a saved flow when ready.
- **Connect to MCP servers in parallel.** When several servers are configured, chat can start as soon as the slowest server finishes connecting.

## 1.0.39

- **See which background tasks need attention.** Press ↓ with an empty input or Alt+↓ with a draft to open the first pending question or permission request. Use `/agents` for the full list.
- **Retry a background task** from its latest attempt with R, or press E to edit the request first. Browse attempts with ← and →. Your chat draft stays in place.
- **Shortcuts and notifications fit small terminals.** Press ? for contextual shortcuts. Esc closes help without interrupting work.
- **`/clear` clears terminal scrollback** along with the chat.

## 1.0.38

- **Resume a paused flow in chat.** Type or dictate your reply. Use Tab to switch between waiting flows and Esc to return to chat.
- **Follow up with the agent doing the work.** During a parallel step, prefix your message with `#id` to choose the recipient. Kleene keeps the draft when the recipient is unclear.
- **Ctrl+F or `/voice` toggles voice.** Use `/voice on` and `/voice off` for explicit control. Cancelling dictation preserves the draft you typed.
- **Voice now uses Parakeet and BlueTTS on every platform.** The system speech option and the `human` and `system` commands have been removed. The first start asks before downloading missing files from superseva.pro (about 890 MB for both models). Existing models stay in the local cache.
- **The model picker** now lists Claude, Codex, Cursor and Local / API in that order.

## 1.0.37

- **A resumed conversation shows what was said**: the last 40 messages of the person and of the model come back to the screen, without tool calls and kleene's own notes.
- **A long pasted text stays folded in the conversation** as `[Pasted text · N lines]` after it is sent; a click opens it in full.

## 1.0.36

- **Long conversations are summarized automatically** at an estimated 60,000 tokens by default. Recent exchanges and the current request stay in context, and the full history stays on disk. Set `compact_after_tokens` to change the threshold or to `0` to disable summaries.
- **Codex, Claude Code and Cursor fit the transcript to the prompt budget** when starting a process. Kleene also checks Codex's 1,048,576-character input limit and reports an oversized request without retrying it as a connection error.

## 1.0.35

- **A message comes first during an MCP call too**: a long call (a bake, a render) moves to the background as a command does, and **Ctrl+B** sends it there. Before, the message waited for the call's end.
- **A message to a background agent comes first for it**: the command or the agent it waits on moves to the background, and **Ctrl+B** works in its view. A command an agent sent there is stopped with the agent.
- **A background agent's report waits for the message you just sent**: it no longer starts first and keeps your message waiting, shown as read.
- **`/clear` and `/resume` stop the background work of the conversation before**, and none of its reports comes into the new one.
- **An MCP server is stopped with all it started** (a Blender, a browser, what `npx` runs), and when kleene ends.
- **A message taken back with ↑** after the call went to the background for it: the model is told so, not asked to answer a message that is gone.
- **An agent's worktree with nothing in it is removed** when the agent ends, with its branch.
- The task list shows how far the item at work is right after its spinner: `⠋ 40% step 3`.

## 1.0.34

- **Conversations and flow runs are in `~/.kleene/projects/<its path>/sessions/`**, not in the project: a project keeps only its configuration. `<project>/.kleene/sessions` is moved there, once, when kleene starts in the project.
- **Tab after `/flow ` completes the names of your flows.**

## 1.0.33

- **All memory is in `~/.kleene`**, as Claude Code's is in `~/.claude`: yours in `~/.kleene/memory/`, a project's in `~/.kleene/projects/<its path>/memory/`. What was kept in `~/.config/kleene/memory` and `<project>/.kleene/memory` is moved there, once, when kleene starts in the project.
- **`/import`** takes the memory of Claude Code, Codex and Cursor in: what is true of you in every project goes to your memory, what is about this project to the project's.

## 1.0.32

- **An agent's state may be tried again**: with `tries` and `failed`, a step whose agent did not finish leaves the run waiting there, `/flow resume <run> again` runs it once more, and after `tries` times in a row the run goes to `failed`. Without them a step that does not finish ends the run, as before.
- **A command is told when it is asked once more**: `KLEENE_WORD` is `again` then, and empty the first time the run is in its state.

## 1.0.31

- **A word told from outside counts each state's `most` anew**: a state passed over to `past` works again once a person has said the run goes on. A command's `again` is no such word, and `most_steps` still counts the whole run.
- **A command state may lead `back`**, where the run came from: by a word told to it while it waits, or by the `NEXT: back` it prints.

## 1.0.30

- **A flow's state may be a command of your own, with no model**: `run = "<command>"` in place of a task. What it prints is the state's report, and its last `NEXT: <word>` line (or `next`) names the state after it, so a program that knows the facts decides the way and does what is to be done on the way. A command that fails or names no word leaves the run waiting there; `/flow resume <run> again` runs it once more. It is told `KLEENE_FROM`, the state before it.
- **A state's `most` and `past`** bound how many times it works in one run, and say where the run goes the time after; **`most_steps`** at a flow's top is the number of its agents' steps, 20 where it names none.

## 1.0.29

- **Each background agent works in a Git worktree of its own**, `.kleene/worktrees/agent-<pid>-<n>` on its own branch, so agents at work together never write the same files; the main agent merges their branches when they have finished. Outside a Git repository, or without a commit, they work in the project as before.
- **The task list shows how far the item at work is**: its box turns, and the model's `progress` (0–100) is shown beside it.

## 1.0.28

- **Reasoning is shown in full** on the screen: a turn's "Thinking…" is no longer folded to "Thought for Ns", so an answer to a message sent while the turn works is seen at once. Ctrl+O and a click still fold it.
- **A background command that ended** is answered in a line when nothing depends on it, and its output is said to be as of when it ran. Exit code 141 (a pipe closed by its reader, as `| head` does) is said not to be a failure.
- **The architecture records are 0001–0011**: renumbered and cut to what holds now; links follow.

## 1.0.27

- **A closed sandbox for a server that runs kleene for other people**: `"sandbox"` in the person's settings (`true`,
  or `{"read": [...], "write": [...], "network": bool}`; never a project's, so a repository cannot open it; a value
  of another shape closes it with nothing named). `read` lets the commands read only the system's programs,
  libraries and `/etc`, where they write and the folders named, and of the temp folder only kleene's own. On Linux
  bwrap binds those alone, gives a `/tmp` of their own and namespaces of pid, ipc and uts, so no other process nor
  its environment in `/proc` is seen; on macOS the profile denies reading but there.

## 1.0.26

- **`kleene run` for a program that runs it for others**: `kleene run -` reads the request from stdin, so a long
  one, or one nobody else is to read, stays off the command line. `--max-turns` (`KLEENE_MAX_TURNS`, `max_turns`)
  bounds the model calls of the work on one message, background agents' included; `--max-budget-usd`
  (`KLEENE_MAX_BUDGET_USD`, `max_budget_usd`) bounds the dollars of the whole run where the model says what a call
  cost (Claude Code, an endpoint's `usage.cost`). Each stops the turn with its own stop and exit 1.
- **`tool_output` in the settings** bounds what a tool hands the model: `shell_chars` keeps a longer command output
  whole in a file it names and shows its beginning and end, `mcp_chars` cuts a longer MCP answer and says so. Unset,
  nothing changes.

- **The agent searches the web without Chrome** (a server, `KLEENE_NO_BROWSER=1`): `web_search` is then made by the
  program of the agent's model, with its own web search (Claude Code, Codex, Cursor's agent), in a run of its own
  under the same sign-in. `"search": "model"` chooses it where Chrome is there too; with Chrome connected nothing
  changes.
- **A message taken back with ↑ is not said to have stopped the turn**: the line under the input says it is back
  in the input and the turn works on; "Stopped." is said only when the turn was stopped.

## 1.0.25

- **A flow can wait for a word from outside**: a state with no `task` keeps the run in `<sessions>/flows/<run>.json`
  and stops; `/flow resume <run> <word> [what to add]` goes on with it from any kleene of the project. `on` at the
  top of the file holds words every waiting state takes, and a word may lead `back`. Flows have the hooks
  `flow_start`, `step_start`, `step_end`, `flow_waits`, `flow_end`, and a state may name its own `model`, `effort`
  and `fallback`.
- **Models to fall back on** (`fallback` in the settings, `KLEENE_FALLBACK`, an agent or a flow): when a model is not
  there (limit hit, overloaded, signed out), the next takes the same call and you are told.
- **`kleene run --commands`**: a program at the other end, with events as JSON lines out and commands (answers,
  cancel, say, flow) as JSON lines in.
- **An MCP tool that sends something to people is a publication** (`_meta` `kleene/publication`, or `publishes` in
  the settings): in `auto` mode it needs your rule or your yes, as a push does.
- **Long sessions with Claude Code keep their tools**: a restarted process no longer gets "No such tool", the
  engine dropping old results no longer restarts the live process, and a session that waits on a call is never
  evicted.
- **Faster**: reads (`read`, `grep`, `glob`) of one reply run at once, with Claude Code too; in `claude:auto`, a short
  reply that goes on with the work ("yes", "go on") keeps the work's level without asking the judge.
- **`auto` mode keeps each question it asks** in `<sessions>/asks.jsonl` (what, why, your answer), and the first
  reasoning of a turn is shown in full.

## 1.0.24

- **A background agent or command that ends while you are not waiting for it wakes kleene**: it reads the report
  as a turn of its own and tells you what came of it, without your asking. Stopped agents do not wake it. In
  `kleene run` the same: it waits for the agents it started and reads their reports instead of stopping them.
- **The agents' rows under the input show what each does now**: its last tool, or the last line a command printed.
- **With `claude:auto`, the main agent that hands work to background agents is chosen by what it does itself**
  (splitting, reading reports, answering), not by the size of the work it hands over, so it no longer runs on the
  strongest model for work its agents do.
- **A command a deny rule refuses in part refuses only that part for the rest of the turn**: of
  `git push && gh pr create` with pull requests denied, the push still goes when asked on its own.

## 1.0.23

- **A spoken request is sent by "start" and cleared by "cancel"** («старт», «отмена»), said as a sentence of their
  own: after a pause, or at the end of what you say. "Kleene" begins it as before, and is known in more of the ways
  the recognition writes it. Words of your own: `voice_send`, `voice_cancel`. The voice's keys are gone, with `/voice keys`,
  `kleene voice key` and the settings `voice_key_send` and `voice_key_drop`: the three words do it.
- **"Cancel" cuts kleene's voice short**, without headphones too; nothing else is listened for while it speaks.
- **A red circle at the input's bottom right shows the voice is on**, with the word it waits for: still with
  «kleene» while it waits, blinking with «start» · «cancel» while a request is said.
- **Ctrl+F (or Alt+M) turns the voice on and off** (`/voice human`, `/voice off`), in kleene's own window.
- **The keys follow one rule**: each of kleene's own actions has a Ctrl key, which every terminal and keyboard
  layout sends. Ctrl+Q opens the task list (Alt+T as before), Ctrl+O opens a collapsed paste (it was Ctrl+P, which
  is the history's alone now). On macOS the Alt keys work in a terminal as it comes: Option+P, +T, +M are taken.
- **`/settings` shows what is set now** (model, effort, mode, voice and its words, layout fix, web search) and what
  changes each.
- **One kleene has the voice at a time**: turned on in a second kleene, it goes off in the first, so that two do
  not take one request and answer together.
- **The voice's three words are learnt in your own voice and known by their sound**: a word said alone that the
  recognition wrote wrong («стар» for «старт», "clean" for "kleene") is still the word, from the third time you
  have said it. Measured on twenty voices: the writing knew 23 of 60, the sound 50, and no other speech was taken
  for a word.
- **kleene sees and works in the Unity editor you have open**, as it does in Blender and Godot: `kleene art install
  unity` puts a bridge into the project you are in; kleene then reads the scene, its objects and your selection,
  sees the scene from where your scene view looks, and runs C# in the editor, with your project's scripts to call.
  A Unity run without its window on a project the editor has open says so, where it said "fatal error".

## 1.0.22

- **kleene sees and works in the Blender and the Godot editor you have open.** `kleene art install` puts a bridge
  into your Blender, `kleene art install godot` into the Godot project you are in. Then "the selected one" and "what
  I am looking at" mean something: kleene reads the scene, your selection and the view as it is on your screen, and
  runs Python or GDScript there. In Blender what it did is one step of your undo. Only your own kleene is answered:
  the bridge and kleene prove one secret to each other, kept in your settings folder.
- **A model is measured as an artist checks it**: texels a metre of each object and how unlike the objects are in
  it, UV islands and mirrored faces, a skeleton's bones and the vertices none moves, animations, textures whose file
  is missing, video memory and draws, what a scene holds beside its meshes, and how far a lighter model's surface
  lies from its source in millimetres.
- **A model is shown as its topology, in clay, with a checker through its unwrap, with the faces that point in
  marked, or as its unwrap; and laid over a reference picture**, with how much the two shapes share.
- **Textures are worked on exactly, with nothing generated** (`image_edit`): channels packed, a normal map from
  heights or with its green turned over, edges made to meet, sides made powers of two, a material shown on a ball.
- **A model is converted with what an engine wants made on the way** (`model_convert`): levels of detail, collision
  hulls, a second unwrap for baked light; the file written is read back and what it lost is said.
- **A project's budgets are checked on every asset**: `.kleene/art.json` names them, the agent checks with
  `asset_check`, a build with `kleene art check`.
- **A 3D model is generated by a command of your own** (`tools.modelgen`), measured and shown as it comes.
- **Godot projects**: read as files (`godot_check`) and run without a window (`godot_run`), with a guide of their
  own.
- **A bake and a Cycles render use the graphics card**: a 4096 bake of two maps took 46 s, now 17 s.
- **In Chrome kleene acts with the browser's own input and reads the console and the requests**; each kleene works
  in a tab group of its own; only your own kleene may use your browser, the extension and kleene proving a secret
  that `kleene browser install` makes. `kleene browser install firefox` writes the extension for Firefox.

## 1.0.21

- **Faster with Claude Code, Codex or Cursor's agent as the model.** A step no longer waits 0.4 s for a second call
  (the same five-call task: 5.5 s to 3.9 s with Claude Code, 16.7 s to 10.7 s with Cursor's agent). Claude Code's
  process is kept from one of your turns to the next and given only what was said since: about a second less each
  turn. Cursor's agent starts knowing who is signed in, 2.5 s sooner.
- **Auto mode asks less.** The text of a heredoc (a file being written, a script) and where a command's input comes
  from are no command; what a `$(…)` runs is read as a command of its own; a GraphQL query reads; a command that goes
  to the temporary folders (`cd $TMPDIR && rm -rf ws`) may clear what is there. Of 1826 commands of real work it asked
  about 141, now 88, of which 73 are a `git push`.
- **A message typed while a turn works is read first**: the command the turn waits on goes to the background by
  itself, and the message waits in a `❯` block that says what it waits for.
- **The task list is one row above the input**, how far the work is and the step at hand; a click or Alt+T shows
  every step. The list and the waiting messages take a third of the screen at most.
- **A click on a result, a diff or the reasoning shown in short opens it in place**, and Ctrl+O opens the last one.
- **A command typed with the Russian layout on is the command meant**: `/рудз` is `/help`, `!пше ыефегы -ыи` is
  `!git status -sb`; your own words are kept.
- **`/settings`** gathers `layout`, `permissions` and `memory`; the old commands still work.
- **The keys shown for `?` are in columns**, as many as the terminal has room for, none cut short; the status line
  sits on the input.
- **Agents and background commands end cleanly**: a panic on an agent's thread is said as its failure and its place
  is free again; a process dropped while it runs is stopped; ended by a signal, kleene stops its commands and removes
  its scratch folder.

## 1.0.20

- **Cursor's agent is a model**, beside Claude Code and Codex: `--model cursor` (or `cursor:<model>`, one of
  `cursor-agent --list-models`), and **Cursor** in `/model`. It works with kleene's tools alone, under your Cursor
  sign-in, and sees pictures.
- **`claude`, `codex` and `cursor` choose among pools of models**, light, medium and heavy: a model your plan has not
  gives way to the next of its pool. `cursor:auto` takes a quarter fewer tokens than Cursor's own Auto.
- **The keys of kleene's model (`KLEENE_API_KEY`, `OPENAI_API_KEY`) no longer reach the commands it runs.**
- **A message typed while a turn worked is answered with a word first**, that it is taken, before the work.
- **Claude Code sees a picture a tool returns** (`read` of a PNG): before, it was told only the file's size.
- **The voice's words show in the input as they are heard**: while the microphone is on for a request, a red circle
  blinks at the bottom right of the input and the words come into it as if typed; the keyboard works on them at the
  same time. The key pressed again sends the input as it stands (what you edited is sent, an emptied input sends
  nothing); Ctrl+Alt+Esc erases it and sends nothing; Enter sends what is typed and drops the voice's request.
- **A reply with two `<say>` blocks is said once**, by the last: "Привет! Всё хорошо… Всё хорошо…" was said twice.

## 1.0.19

- **kleene draws a screen of its own** (ratatui, the terminal's alternate screen): the conversation is kept and
  scrolled by kleene (wheel, PgUp/PgDn), a text of it is selected by dragging the mouse and copied when the button is
  released. Each agent shown has a history of its own, under the header, a line saying who started it and its task.
  `--inline` keeps the old way, in the terminal's scrollback.
- **A line that begins with `!` is marked**: the input's box and prompt turn yellow, it is a shell command.
- **A newer kleene is shown above the agents' list**, and a click on it updates.

- **The voice's keys speak the voice's language**: the `/voice keys` card and the errors of the keys (a wrong key in
  the settings, a key another program holds, no kleene to press `kleene voice key` in) are in Russian when the voice is.

- **Ctrl+X Ctrl+S pressed again no longer stops the turn**: once what the turn waited on had gone to the background, a
  second press before the message was read found nothing waiting and stopped the whole turn; the model then took the
  work up again and started the same command or agent twice.
- **The agents' list shows each agent's own number**, the one the model and its notes name, not its row: with agents
  done and gone from the list, "agent 4" was shown as 2.
- **The web is searched in your Chrome only**: Brave Search, Tavily and SearXNG are gone (`search` is `chrome` or
  `off`; one of them named says so, and the search is off).
- **The search in Chrome reads better** (ways taken from SearXNG): the results are read as soon as they are on the
  page, a page found twice is listed once, addresses lose the parameters that only track (`utm_…`, `gclid`, `fbclid`…),
  Google's `/url?q=` links are followed to the result, a snippet is cut at a word, a word beginning with `!` no longer
  sends DuckDuckGo to another site, and an engine that asks whether a person is searching is skipped for 5 minutes, a
  page of cookie consent said apart. Reload the extension (`kleene browser install`, then ↻) to have it.

## 1.0.18

- **A key in place of the voice's words**: while the voice is on, Ctrl+Alt+Space (Control+Option+Space on macOS)
  begins a request and sends it, and Ctrl+Alt+Esc drops it, whichever program is in front, with nothing to set up, on
  macOS, Windows and Linux under X11. `/voice keys` (or `"voice_key_send"` and `"voice_key_drop"` in the settings) chooses other keys.
  Under Wayland `kleene voice key` (and `kleene voice key cancel`) does the same from a shortcut of the desktop's.
- **The voice has one command, `/voice`**: `/voice-language` and `/voice-words` are gone, the language comes from the
  settings or your profile (English by default), and its texts no longer tell the words to say.
- **A background agent is listed by its task**, not by its number.

## 1.0.17

- **A tool call a local model writes as broken text no longer ends the turn** as if it were the answer: the model is
  asked to make the call again.
- **A picture made over one that was there can be put back** (`asset_restore`): the image generator and the cut-out now
  keep the file they write over, and the agent is told that it replaced one.
- **A command refused for one part of it says which**, and the agent runs the rest.
- **A merge conflict is resolved to the end**: a file put right and not staged is named to the agent until it runs
  `git add`.
- **A local model no longer goes over a cause it found until its time runs out**: two rules of the prompt that made it
  reason more are gone.
- **A review changes nothing and points at the right lines**: asked to check or review, the agent reports and does not
  fix; output without line numbers says so to the model, and a file read with `cd <folder> && cat` comes numbered, as
  `read` gives it.
- **A GitLab merge request is reviewed with no `glab` and no token** when the project's `origin` has it.
- **Lighter models and resized pictures**: the guides carry a tested script for a triangle budget, and a picture is never
  enlarged to fit a limit.
- **A 3D model's facts say whether it has a skeleton and which animations**, so that a walk asked of a model with no
  skeleton is answered with what is missing. In a Unity project the agent is sent to the Unity guide.
- **A 3D model's facts say where its origin is**, from the centre of its bottom: a model put on the floor is seen to
  stand on its origin.
- **A 3D model's facts say whether its UVs overlap**, and a good unwrap is no longer refused for a bake. A model is turned
  into another format by Blender's own importers, its axes kept.

## 1.0.16

- **`kleene --resume <id>` continues that conversation**, and leaving kleene says the command that comes back to the
  one you were in.
- **Ctrl+B sends the running command or agent to the background, and the turn goes on**, as in Claude Code; it no
  longer sends the whole turn there. A call that runs long says so.
- **Ctrl+X Ctrl+S, or Ctrl+Enter, sends a waiting message now**, and a model that goes on without answering you is
  reminded once.
- **The task list is kept up**: a model that works on without marking what is done is reminded of its list.
- **↑ takes back a message not yet read**, to change it and send it again.
- **A running command shows its last line**, and a click on it, or Ctrl+O, opens its output. A click on an agent under
  the input shows that agent.
- **Ctrl+C interrupts first**: with nothing at work it clears the text, then exits.
- **A turn has no limit of steps**: it no longer stops after 150 model calls.
- **`/rewind` no longer overwrites your own changes without a word**: a file changed after the turn did is named, and
  nothing is put back until you ask the same again.
- **`/rewind` puts back what a shell command changed**, made, removed or renamed, with its permissions; until now only
  what kleene's own tools changed. What it could not keep (a file over 10 MB that Git does not have, one moved in from
  elsewhere) it names. Commits and branches stay as they are, and what Git ignores is not looked at.
- **The agent searches the web** (`web_search`): through your Chrome, with no key, once `kleene browser install` was run;
  or through Brave Search, Tavily or a SearXNG instance, when `search` in your settings or `KLEENE_SEARCH` names one.
  `"search": "off"` turns it off.
- **Several Chrome profiles at once**: give each a name in kleene's extension, and say which to work in. Until now the
  one connected last was used. Run `kleene browser install` and press ↻ on the extension's card.
- **A reply cut off at the token limit no longer ends the turn as done**: the model goes on from where it stopped, a
  call cut inside its arguments is never run, and after four cuts running the turn says the answer is not whole.
- **A model of `auto` that fails at the work gives way to the next stronger one** in the next turn, until the work is
  done; a line says which takes over and why.
- **`--sandbox` isolates commands on Windows too**: they write only in the project, kleene's temp folder and the
  caches. It needs `busybox` (`scoop install busybox`), and kleene says so where it isolates nothing. It holds less
  than elsewhere, and kleene says that at the start: a command can still delete and rename files anywhere, and reaches
  the network with or without `--web`.
- **`unity_check` says what is really missing**: every missing asset was called a pink material, a texture too. It now
  says what each was for and what you will see, and reports a reference to an object its asset cannot have.
- **`model_facts` says how much of the outline a lighter model keeps** (`source`: the model it was made from), and a
  glTF file's tangents, second UVs, compression and picture formats.

## 1.0.15

- **A permission question offers what to allow**: this once, this very command, any command of its kind
  (`git push *`), or no. "Don't ask again" to a push no longer allows every push unasked: that is the third answer.
- **An allow rule covers only what it names**: `git push && rm -rf ~` ran unasked under a rule for `git push`, and
  `cargo test:*` allowed whatever followed `cargo test;`. The parts of a command are now judged one by one.
- **"kleene send" sends a spoken request, "kleene don't send" drops it** («клини отправь», «клини не отправляй»).
  There is no last word any more: "over and out" and «приём» send nothing, «отмена» alone no longer drops a dictation,
  `voice_end` is not read, and `/voice-words` takes one word.
- **Reading GitHub into a file no longer asks**: a command with `gh` or `curl` that only reads, and sends its output to
  a file, was taken for a publication and asked in every mode, auto too.

## 1.0.14

- **The agent manages its background agents**: it lists them, tells one more while it works, and stops one or all.
- **A message typed while the agent works is shown as "not read yet"** until the model reads it, and the model is told
  to answer you before it goes on. With a background agent in view, what you type goes to that agent.
- **`--sandbox` isolates commands on Linux too** (with `bwrap`), and says so where it isolates nothing.
- The artist's guides are corrected where they named arguments no tool has, or a wrong order of Blender steps.
- **The `after_edit` and `turn_end` hooks run again**: they were read from the settings and never run. What they say is
  shown to you, and `after_edit`'s to the model too.
- **A missing token is asked for**: kleene no longer looks for one in files nobody named (an old `.env.local`). What it
  needs to read in the service it looks up in your Chrome, where you are signed in, and changes nothing there unasked.

## 1.0.13

- **The mouse selects in the text you are typing**: drag, or double click a word; Ctrl+C or a right click copies it,
  Ctrl+X cuts it, and what you type or paste takes its place. A right click with nothing selected pastes, and Ctrl+V
  pastes the clipboard's text too, not only a picture.

## 1.0.12

- **kleene remembers by itself** what took it effort to find out or you told it: how the tests are run, a decision, a
  rule of the project. Each is a note in `.kleene/memory/notes/`; a conversation starts with their titles alone and
  reads a note when it needs it. What is about you, in every project, is kept apart.
- **The voice waits for a word**: say "kleene", then what you want, with any pauses, then "over and out"
  («приём» in Russian) to send it. Before the first word nothing is listened to, and silence no longer sends a
  request. Commands go right after the first word ("kleene, cancel").
- **The two words are yours to choose**: `/voice-words jarvis finito`, or `voice_start` and `voice_end` in the settings.
- **A knock, a cough or a keyboard no longer becomes words** in what you dictate: a small model inside kleene tells
  speech from noise.
- **A click puts the cursor** where you click in the text you are typing. The wheel and selecting text are the
  terminal's: the first turn of the wheel, or a press beside the input, gives them back for a few seconds.
- **The layout switch knows English typed in Russian letters** much better: `сщььше` is "commit", `руддщб` "hello,",
  `вщтэе` "don't"; and Russian words after an English one («шеф», «суд») stay as they are.
- **The voice says what it is going to do, what turned out on the way when you would want to know it, and what came of
  it**; it asks only what it cannot decide without you.
- In Russian the voice speaks of itself with no gender («готово», «тесты прошли»), and where that cannot be, as a man.

## 1.0.11

- **Pictures are pasted into a message**, as in Claude Code: Ctrl+V (Alt+V on Windows) puts the clipboard's picture in
  as `[Image #1]`, and so does its file dropped on the terminal. A large one is made smaller on Linux and Windows too.
- **The footer shows what is left of your plan** with Claude and Codex, and when it resets: `week 19% left, resets in
  2d 0h`, and the 5-hour limit where the plan has one. It is asked of the agent itself and spends no tokens.
- **A new voice**, made of a longer and louder recording.

## 1.0.10

- **The voice no longer sounds of metal**, in English most of all: it is made of the recording as it is, only its pauses
  are silent. (1.0.9 took the noise out of the speech too.)
- More words are stressed as they are said: «две тысячи двадцать третьего го́да», «три шага́», «длинной строки́» and
  «новые стро́ки».
- For macOS this is the first release since 1.0.8: 1.0.9 was not built for it.

## 1.0.9

- **The Russian voice stresses words as they are said**: «в ло́гах», «по́сты», «ти́кет», «кра́улер», «трёхзна́чная», and
  where the word before tells which, by it: «все поля́» and «из по́ля», «три часа́» and «около ча́са». A word put right no
  longer takes the phrase apart. The rules are checked against a dictionary of 3.2 million forms.
- **It rests where the marks are**: a comma's pause is where the comma stands, all of one length, a full stop's is
  longer, and a dash is a breath. A statement whose voice does not come down at its end is said again, up to five times.
- **A calmer, cleaner voice**: made of a new recording, without its breaths and hiss; a click before or after the words
  is cut.
- **A term the voice heard wrong is understood by its sense**: the model is told that a developer or a 3D artist may be
  speaking, and that a word out of place is likely a term that sounds like it («сохрани вглубь» is GLB).

## 1.0.8

- **The model is chosen for each request**: `claude` and `codex` alone are now `claude:auto` and `codex:auto`. A light
  model judges how hard the request is, and Haiku, Sonnet, Opus or Fable (with Codex, Sol or Astra) does it, at the effort it
  needs; the footer shows which. `claude:default` and `codex:default` are what `claude` and `codex` were.
- **Permission modes as in Claude Code**: manual, accept edits, plan, auto, with Shift+Tab or `--permission-mode`.
  Accept edits runs plain file commands inside the project (`mkdir`, `mv`, `rm`). Plan mode ends with a plan you
  approve, which is then carried out; `/plan <task>` starts it. Auto mode now asks before what cannot be undone
  (`git reset --hard`, `rm -rf` outside the project, `curl … | sh`, `terraform destroy`).
- **Esc stops at once**: also right after Enter, before the model's first word, during the wait after a dropped
  connection, a page being fetched and a `!` command. A message typed meanwhile comes back to the input; it used to
  start as the next turn. A stopped turn is said to be stopped, not done.
- **Codex gets kleene's tools only**: its own shell and other tools are off, and it sends about a third fewer tokens.
- **`/voice` asks who speaks**: human (kleene's own voice), system or off, or say it at once: `/voice system`. The
  choice is kept, and what it needs is offered to be downloaded.
- **The voice needs no `whisper-server`**: speech is recognized in kleene itself by Parakeet v3, 670 MB instead of
  1.6 GB, and with the system's voice on macOS 26 and later by macOS, with nothing to download. `KLEENE_WHISPER_MODEL`
  is gone; `~/.cache/kleene/voice/ggml-large-v3-turbo.bin` is used no more and can be deleted.
- **English terms in Russian speech are understood**: «запушь в мейн и открой пул реквест» reaches the agent as `main`
  and `pull request`. kleene knows about 140 terms, of the trade and of 3D (`UV`, `FBX`, Substance Painter); your own go to `~/.config/kleene/terms.toml`.
- **The Russian voice says a developer's text as a person does**: prepositions are no longer stressed («на запро́сы», not
  «на́ запросы»), file names and versions no longer end the sentence (`app.rs`, `1.0.7`), numbers agree with what they
  count («в трёх файлах», «две задачи»), «мс» and «МБ» are words, `JSON` is «джейсон», and «задеплоил», «запушил»,
  «замок», «сервер» are stressed and said right. Questions for a yes or a no go up at their end more often.
- **Python's `__pycache__` stays where Python puts it**: kleene no longer moves it to `.kleene/pycache`.
- **`**/name` finds a file in the project's root** too.
- A wrong `mode` in the settings is an error; it was taken for auto.
- **`.git` and `.kleene` are closed through links too**: a file tool could write there by a link to them. On a Mac,
  `sed -I` was taken for a command that only reads, and ran without asking.

## 1.0.7

- **The header no longer names the model**: it stays in the scrollback as it was printed, so after `/model` it
  named the old one; the footer shows the model in use.
- **An aside with words in it is an answer**: a model that wrote `<aside>Привет, жду задачи.</aside>` had the marks
  read aloud and shown; now its words are said and shown without them, and only an empty `<aside/>` means "not a
  request". The voice's note to the model says a greeting or a question to it is a request.

## 1.0.6

- **See where kleene works in Chrome**: a teal cursor pulses on clicks, and a rounded activity bar shows
  the extension version. Drag the bar or move it with the keyboard to uncover page controls.
  Kleene's tabs use Chrome's cyan group color. The extension has a teal toolbar icon and its own version, 0.1.1.

## 1.0.5

- **The voice's language is chosen, not guessed**: English unless `/voice-language ru` (or `"voice_language": "ru"`
  in the settings, `KLEENE_VOICE_LANGUAGE=ru`). The recognition is told it, the agent is asked to answer in it, and
  the voice says its own words ("Done.", "Allow it?", "Stopped.") and the answers in it. `/voice-language` sets it
  at once and keeps it for the next start.

## 1.0.4

- **Short words in the wrong layout**: the commonest short words are known by heart (`lf` «да», `ns` «ты», `nfr`
  «так», `шы` "is"), a short word after a Russian one is read as Russian when it reads as a word there («сделай
  nfr» → «сделай так»), and a letter before a word turned goes with it (`z ghjdthbk` → «я проверил»). Names and
  words of the trade (`R`, `git`, `ls`, `mcp`, `ok`) stay as they are typed.

## 1.0.3

- **The wrong keyboard layout, fixed**: Ctrl+T turns the word before the cursor into the other layout (`ghbdtn` →
  «привет», `руддщ` → "hello"; again, back). With `"layout_switch": true` in the settings, a word is turned as you
  finish it, as Punto Switcher does, when its letters read as nonsense and the other layout's as a word; code,
  paths, commands and text in backticks are left alone, and Ctrl+_ takes a switch back. Off unless set:
  `/layout-switch` turns it on or off (`on`, `off`, or over), kept for the next start.
- **`/update` asks GitHub each time**: it no longer said a version was the latest from an answer kept a day.
- **The footer is one line** wherever the short mode line fits beside the model and the effort.
- **A download in a release is never replaced**: a build that comes late keeps the first one, so Homebrew's
  checksum always matches.

## 1.0.2

- **`kleene --help`** is grouped (Model, Permissions, Session, Display), with examples; `browser`, `voice` and
  `art` show only their own arguments, and an unknown action or effort is answered with the ones there are.
- **The voice** keeps its status on screen while it starts, with the download's percent and megabytes, and finds
  the language from the speech (`KLEENE_VOICE_LANGUAGE` pins one): English is no longer heard as Russian.
- **`kleene browser install`** says how to reach the extension's folder, which Chrome's folder window hides:
  ⌘⇧G and the path on macOS, Ctrl+L on Linux.
- **Homebrew** follows each release by itself: its formula is written as soon as the release holds the macOS and
  Linux downloads, whichever comes last.

## 1.0.1

- **The voice fetches what it needs**: `/voice` asks once, on a card, to download the speech recognition's model
  (Whisper large-v3-turbo, 1.6 GB) and the voice that answers (220 MB), and shows how much has come; turned off
  while it comes, the download stops. A model named by `KLEENE_WHISPER_MODEL` is the person's own and never
  written over.
- **The release does not wait on macOS**: each build adds its files to the release when done; apt and dnf are
  updated from Linux's builds, Scoop from Windows's, and Homebrew from macOS's and Linux's.

## 1.0.0

The first release: a coding agent in your terminal that also uses your browser.

### Install

- **macOS and Linux**: `brew install vsdudakov/tap/kleene`.
- **Ubuntu, Debian** (Ubuntu 20.04, Debian 12 and later): kleene's apt repository. **RHEL, Rocky, Alma** (8 and later) and
  **Fedora**: its dnf repository. Both at [vsdudakov.github.io/packages](https://vsdudakov.github.io/packages/),
  signed.
- **Windows**: `scoop bucket add kleene https://github.com/vsdudakov/scoop-bucket` then `scoop install kleene`, or
  the `.msi`.
- Each release also has the `.tar.gz`, `.deb`, `.rpm`, `.msi` and `.zip` downloads and the Chrome extension
  (`kleene-extension-<version>.zip`), each with its SHA-256.

### What it does

- **One agent**, as Claude Code and Codex are: `read`, `edit`, `write`, `glob`, `grep`, `shell`, a task list, and
  agents of its own in the background (four at once, `/bg`, Ctrl+B).
- **Any model**: `/model` (Alt+P) chooses on a card: Claude (Claude Code, then Opus, Sonnet or Haiku), Codex, or
  OpenAI API (an endpoint, OpenAI's or any compatible server's, its API key, and a model from its list). The first
  start asks; the choice is kept, the key in `~/.config/kleene/keys.json`, readable by you alone and sent only to
  its endpoint.
- **Your browser**: your own Chrome, with your sign-ins, in kleene's tab group: open, read, click, type,
  screenshots. `kleene browser install` writes the extension out and says how to load it.
- **Skills, agents, flows and commands of your own**, as files in `.kleene/` (Claude Code's `.claude/` skills and
  subagents work as written). A flow is a state machine of agents: `/flow <name> <input>`.
- **An artist's tools**: Blender, run and measured (models, textures, bakes, renders), pictures, and Unity projects.
- **Voice**: talk instead of typing and hear the answer, in a voice of your own, all on your computer.
- **Your rules**: `allow` and `deny` rules, hooks, and the mode (ask, auto, plan, accept edits); a push or a post
  is asked about unless a rule allows it. A folder is used once you trust it, asked on a card at its first start.
- **What it keeps**: conversations (`/resume`), each turn's files (`/rewind`, Esc Esc), a memory per project and one
  of yours (`/remember`).
- **Updates**: the version is in the header; at the start, at most once a day, kleene says when a newer one is
  out, and `/update` installs it the way kleene was installed (Homebrew, apt, dnf, Scoop or cargo).
  `"update_check": false` or `KLEENE_NO_UPDATE_CHECK=1` turns the check off.
- **Headless**: `kleene run` for one request with nobody at the screen, `--json` for every event as a line.
- **MCP**: your servers, beside kleene's own.
- **A Rust library**: the agent core, `kleene-core`, with models and frontends of your own.
