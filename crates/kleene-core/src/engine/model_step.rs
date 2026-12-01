//! A model state: one model call with the state's tools, then its tool calls
//! through the registry. Sets `model.*`, `edit.*`, `loop.detected` and, for a
//! check run through `shell`, `check.*`.

use super::io::Asker;
use super::{Engine, Run, Stop};
use crate::budget::Budget;
use crate::events::{Event, Phase};
use crate::flow::ModelStep;
use crate::flow::facts::OUTCOME_PREFIX;
use crate::model::{Delta, Reply, Request, ToolCall};
use crate::tools::{Effect, Outcome};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Instant;

/// Progress is reported at most every this many tokens.
const PROGRESS_EVERY: u64 = 8;

static OUTCOME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*Outcome:\s*(\w+)").expect("valid regex"));
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Summary:\s*(.+)").expect("valid regex"));

impl Engine<'_> {
    pub(super) fn model_step(&mut self, step: &ModelStep, run: &mut Run<'_>) -> Result<(), Stop> {
        self.prepare(step, run);
        let mut reply = self.ask(step, run)?;
        let samples = self.config.samples.unwrap_or(step.samples);
        // The budget grows only where one answer was not enough: an edit that
        // applied and left the check failing. Easy fixes stay one call; a
        // missed edit is repaired from a fresh excerpt instead.
        let retrying = run.facts.flag("check.fails") && run.facts.counter("edits") > 0;
        if samples > 1 && retrying && run.check.is_some() && !reply.interrupted {
            reply = self.best_of(step, run, reply, samples);
        }
        self.read_reply(&reply, run);
        if self.config.replay_reasoning && !reply.tool_calls.is_empty() {
            run.conversation.push_reply_with_reasoning(&reply);
        } else {
            run.conversation.push_reply(&reply);
        }
        if reply.interrupted {
            return Err(Stop::Cancelled);
        }
        if reply.tool_calls.is_empty() {
            run.facts.set("model.answered");
            return Ok(());
        }
        run.facts.set("model.called_tools");
        run.changes.new_checkpoint();
        let mut checkpointed = false;
        for (i, call) in reply.tool_calls.iter().enumerate() {
            if self.interrupt.is_raised() {
                for skipped in &reply.tool_calls[i..] {
                    run.conversation.push_tool(&skipped.id, "(interrupted)");
                }
                return Err(Stop::Cancelled);
            }
            if !checkpointed && self.tools.find(&call.name).is_some_and(|s| s.effect == Effect::Change) {
                run.check_before_edit.clone_from(&run.last_check);
                checkpointed = true;
            }
            let result = self.call_tool(call, step, run);
            run.conversation.push_tool(&call.id, &result);
        }
        Ok(())
    }

    /// The first of `samples` answers whose edits pass the check (the first
    /// answer when none does).
    fn best_of(&mut self, step: &ModelStep, run: &mut Run<'_>, first: Reply, samples: u32) -> Reply {
        let effort = step.effort.unwrap_or(self.config.effort);
        let tools = self.tools.schemas(&step.tools);
        let request = Request {
            messages: run.conversation.messages(),
            tools: &tools,
            effort,
            max_tokens: step.max_tokens.unwrap_or(self.config.budget.answer_tokens as u32),
            require_tool: false,
        };
        let mut replies = vec![first];
        let files = crate::code_index::project_files(&self.config.root);
        let located = super::harness::locate::locate(&self.config.root, &files, &run.task, samples as usize);
        let hints = super::samples::hints(&run.context.shown, &located, (samples - 1) as usize);
        for candidate in self.more_answers(&request, &hints) {
            // A candidate is a model call like any: counted, logged, measured.
            run.stats.model_calls += 1;
            let usage = candidate.reply.usage.unwrap_or_default();
            run.stats.tokens_sent += usage.prompt;
            run.stats.tokens_received += usage.completion;
            let calls: Vec<Value> = candidate
                .reply
                .tool_calls
                .iter()
                .map(|c| serde_json::json!({"name": c.name, "arguments": c.arguments}))
                .collect();
            run.log.record(
                "candidate",
                &serde_json::json!({"finish": candidate.reply.finish, "content": candidate.reply.content, "calls": calls}),
            );
            let cost = Event::ModelUsage {
                ttft_ms: candidate.ttft_ms,
                ms: candidate.ms,
                prompt: usage.prompt,
                cached: usage.cached,
                completion: usage.completion,
            };
            self.emit(run, cost);
            replies.push(candidate.reply);
        }
        // The first that passes; else the first that edits at all; else the first.
        let edits = replies.iter().position(|r| r.tool_calls.iter().any(|c| c.name == "edit"));
        match self.passing(&replies, step, run).or(edits) {
            Some(i) => replies.swap_remove(i),
            None => replies.swap_remove(0),
        }
    }

    /// The fragment, a rule's note, and room in the context before the call.
    fn prepare(&mut self, step: &ModelStep, run: &mut Run<'_>) {
        if let Some(name) = &step.prompt
            && run.told.insert(name.clone())
            && let Some(text) = self.library.fragment(name)
        {
            run.conversation.tell(&text);
        }
        if let Some(draft) = run.draft.take() {
            run.conversation.push_user(&draft);
        }
        if let Some(note) = run.note.take() {
            run.conversation.tell(&note);
        }
        run.conversation.stub_old_searches(KEPT_SEARCHES);
        run.conversation.compact(&self.budget(step));
    }

    fn budget(&self, step: &ModelStep) -> Budget {
        let mut budget = self.config.budget;
        if let Some(tokens) = step.budget {
            budget.context_tokens = tokens;
        }
        if let Some(answer) = step.max_tokens {
            budget.answer_tokens = answer as usize;
        }
        budget
    }

    /// One model call. A reply cut off by its token limit is asked again
    /// once with twice the room, and tool calls written as text are taken
    /// as calls; neither counts as a turn of its own.
    fn ask(&mut self, step: &ModelStep, run: &mut Run<'_>) -> Result<Reply, Stop> {
        let effort = run.effort.take().or(step.effort).unwrap_or(self.config.effort);
        let tools = self.tools.schemas(&step.tools);
        let messages = run.conversation.messages().to_vec();
        let mut request = Request {
            messages: &messages,
            tools: &tools,
            effort,
            max_tokens: step.max_tokens.unwrap_or(self.config.budget.answer_tokens as u32),
            require_tool: std::mem::take(&mut run.require_tool),
        };
        let mut reply = self.ask_once(&request, run)?;
        if reply.finish.as_deref() == Some("length") && !reply.interrupted {
            request.max_tokens = (request.max_tokens * 2).min(MOST_ANSWER_TOKENS);
            run.log.record("continued", &serde_json::json!({"max_tokens": request.max_tokens}));
            reply = self.ask_once(&request, run)?;
            run.facts.count("turns", -1);
            run.facts.count("since_edit", -1);
        }
        if reply.tool_calls.is_empty() && !tools_of(&tools).is_empty() {
            let rescued = crate::model::repair::rescue(&reply.content, &tools_of(&tools));
            if !rescued.is_empty() {
                run.log.record("rescued", &serde_json::json!({"calls": rescued.len()}));
                reply.tool_calls = rescued;
            }
        }
        Ok(reply)
    }

    fn ask_once(&mut self, request: &Request<'_>, run: &mut Run<'_>) -> Result<Reply, Stop> {
        let effort = request.effort;
        run.log.write(&Event::ModelStarted { effort });
        self.io.emit(Event::ModelStarted { effort });
        let started = Instant::now();
        let mut thinking_ended: Option<Instant> = None;
        let mut first_token: Option<Instant> = None;
        let mut tokens = 0u64;
        let mut phase = Phase::Thinking;
        let io = &mut *self.io;
        let answer = self.model.complete(request, self.interrupt, &mut |delta| {
            tokens += 1;
            first_token.get_or_insert_with(Instant::now);
            let now = match delta {
                Delta::Reasoning(_) => Phase::Thinking,
                Delta::Text(_) => Phase::Writing,
                Delta::Tool(_) => Phase::Calling,
            };
            if now != Phase::Thinking && thinking_ended.is_none() {
                thinking_ended = Some(Instant::now());
            }
            if now != phase || tokens.is_multiple_of(PROGRESS_EVERY) {
                phase = now;
                io.emit(Event::ModelProgress { phase, tokens });
            }
        });
        let reply = answer.map_err(|e| Stop::Failed(e.to_string()))?;
        let calls: Vec<Value> =
            reply.tool_calls.iter().map(|c| serde_json::json!({"name": c.name, "arguments": c.arguments})).collect();
        run.log.record(
            "reply",
            &serde_json::json!({"finish": reply.finish, "content": reply.content, "calls": calls,
                "reasoning_chars": reply.reasoning.len()}),
        );
        run.stats.model_calls += 1;
        run.facts.count("turns", 1);
        run.facts.count("since_edit", 1);
        let usage = reply.usage.unwrap_or_default();
        let ttft = first_token.map_or(0, |t| t.duration_since(started).as_millis() as u64);
        let cost = Event::ModelUsage {
            ttft_ms: ttft,
            ms: started.elapsed().as_millis() as u64,
            prompt: usage.prompt,
            cached: usage.cached,
            completion: usage.completion,
        };
        self.emit(run, cost);
        run.stats.tokens_sent += usage.prompt;
        run.stats.tokens_received += if usage.completion > 0 { usage.completion } else { tokens };
        if !reply.reasoning.trim().is_empty() {
            let seconds = thinking_ended.unwrap_or_else(Instant::now).duration_since(started).as_secs_f64();
            self.emit(run, Event::Thought { text: reply.reasoning.trim().to_string(), seconds });
        }
        Ok(reply)
    }

    /// The words of a reply: shown, its `Summary:` kept, its `Outcome:` a fact.
    fn read_reply(&mut self, reply: &Reply, run: &mut Run<'_>) {
        let text = reply.content.trim();
        if text.is_empty() {
            return;
        }
        if let Some(c) = SUMMARY.captures(text) {
            run.summary = Some(c[1].trim().to_string());
        }
        if !super::harness::review::needs_of(text).is_empty() {
            run.facts.set("model.needs");
        }
        if let Some(c) = OUTCOME.captures(text) {
            run.facts.set(&format!("{OUTCOME_PREFIX}{}", c[1].to_lowercase()));
        }
        self.emit(run, Event::Answer { text: text.to_string() });
    }

    /// One tool call, start to end; returns what the model is told.
    fn call_tool(&mut self, call: &ToolCall, step: &ModelStep, run: &mut Run<'_>) -> String {
        let title = self.tools.title(call);
        run.stats.tool_calls += 1;
        let args = call.args();
        if !run.seen_calls.insert(signature(call, &args)) {
            run.facts.set("loop.detected");
            run.facts.count("loops", 1);
            return "You made this exact call before; its result is above.".into();
        }
        let spec = self.tools.find(&call.name).cloned();
        if let Some(path) = args.get("path").and_then(Value::as_str) {
            if spec.as_ref().is_some_and(|s| s.effect == Effect::Change) {
                run.changes.keep(&self.config.root, path.trim_start_matches("./"));
            }
        } else if spec.as_ref().is_some_and(|s| s.effect == Effect::Change) {
            for path in run.context.shown.clone() {
                run.changes.keep(&self.config.root, &path);
            }
        }
        self.emit(run, Event::ToolStarted { title: title.clone() });
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default();
        let guarded = spec.as_ref().is_some_and(|s| s.effect == Effect::Execute)
            && !self.config.protect.is_empty()
            && !crate::tools::read_only::is_read_only(command);
        let before = if guarded { self.protected_files() } else { BTreeMap::new() };
        let mut outcome = match call.name.as_str() {
            "start_agent" => self.start_agent(&args, step, run),
            "agent_result" => self.agent_result(&args, run),
            _ => self.gated_call(call, step, run),
        };
        if guarded {
            let undone = self.undo_protected(&before);
            if !undone.is_empty() {
                outcome.for_model.push_str(&format!(
                    "\n\nThe command changed protected files; they were put back: {}. Do not change them.",
                    undone.join(", ")
                ));
            }
        }
        read_outcome(spec.as_ref().map(|s| (s.effect, s.name.as_str())), &args, &outcome, run);
        let mut for_model = self.config.budget.clip(&outcome.for_model, "a narrower call");
        let edited = outcome.ok && spec.as_ref().is_some_and(|s| s.effect == Effect::Change);
        if edited && let Some(path) = args.get("path").and_then(Value::as_str) {
            run.conversation.forget_reads_of(path.trim_start_matches("./"));
        }
        if edited && !self.permissions.hooks.after_edit.is_empty() {
            let path = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
            let env =
                [("KLEENE_TOOL", title.as_str()), ("KLEENE_TITLE", title.as_str()), ("KLEENE_FILE", path.as_str())];
            let said = crate::hooks::run(&self.permissions.hooks.after_edit, &self.config.root, &env, self.interrupt);
            let text = match said {
                Ok(t) if t.is_empty() => None,
                Ok(t) => Some(t),
                Err(e) => Some(e),
            };
            if let Some(text) = text {
                for_model.push_str(&format!("\n\n{text}"));
                self.emit(run, Event::Note { tone: crate::events::Tone::Info, text });
            }
        }
        if step.diagnostics && outcome.ok && spec.as_ref().is_some_and(|s| s.effect == Effect::Change) {
            let path =
                args.get("path").and_then(Value::as_str).unwrap_or_default().trim_start_matches("./").to_string();
            if let Some(found) = self.diagnose(&path) {
                for_model.push_str(&format!("\n\n{found}"));
            }
        }
        self.emit(run, Event::ToolFinished { title, ok: outcome.ok, view: outcome.view });
        for_model
    }

    /// Whether the call would go ahead with no question and no refusal: the
    /// state offers it, and it is [`Engine::quietly_allowed_change`].
    pub(super) fn quietly_allowed(&mut self, call: &ToolCall, step: &ModelStep, run: &mut Run<'_>) -> bool {
        tools_of(&self.tools.schemas(&step.tools)).contains(&call.name)
            && self.quietly_allowed_change(&call.name, &call.args(), step.read_only, run)
    }

    /// Whether the gate lets the call through silently (mode, rules, plan
    /// mode, a read-only step, a unit's files) and a change touches no
    /// protected file the run did not write itself. The check a harness
    /// step makes before it changes a file on its own (a mutant) too.
    pub(super) fn quietly_allowed_change(
        &mut self,
        tool: &str,
        args: &Value,
        read_only: bool,
        run: &mut Run<'_>,
    ) -> bool {
        let Some(spec) = self.tools.find(tool).cloned() else { return false };
        if let Some(path) = args.get("path").and_then(Value::as_str) {
            let path = path.trim_start_matches("./");
            if spec.effect == Effect::Change
                && crate::tools::builtin::files::is_protected(path, &self.config.protect)
                && !run.context.created.iter().any(|c| c == path)
            {
                return false;
            }
        }
        let log = &mut run.log;
        let mut write = |e: &Event| log.write(e);
        let mut asker = Asker {
            io: &mut *self.io,
            permissions: &mut *self.permissions,
            next_id: &mut run.next_id,
            waited: &mut run.waited,
            read_only,
            scope: self.unit,
            access: &mut *self.access,
            interrupt: self.interrupt,
            root: &self.config.root,
            log: &mut write,
        };
        asker.admits_silently(&spec, args)
    }

    /// The files the `--protect` globs hold, with their bytes.
    fn protected_files(&self) -> BTreeMap<String, Vec<u8>> {
        let root = &self.config.root;
        super::samples::walk(root, root)
            .into_iter()
            .filter(|f| self.config.protect.iter().any(|g| crate::tools::builtin::files::glob_match(g, f)))
            .filter_map(|f| std::fs::read(root.join(&f)).ok().map(|bytes| (f, bytes)))
            .collect()
    }

    /// Puts protected files back as they were before a command, and removes
    /// files it created where the globs allow no change; what it undid.
    fn undo_protected(&self, before: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
        let root = &self.config.root;
        let now = self.protected_files();
        let mut undone = Vec::new();
        for (path, bytes) in before {
            if now.get(path) != Some(bytes) && std::fs::write(root.join(path), bytes).is_ok() {
                undone.push(path.clone());
            }
        }
        for path in now.keys().filter(|p| !before.contains_key(*p)) {
            if std::fs::remove_file(root.join(path)).is_ok() {
                undone.push(path.clone());
            }
        }
        undone
    }

    /// The model asks for a background agent; the harness decides. One that
    /// only reads (a read-only chat runs the `explore` flow, a review) starts
    /// without a question; one that may change files goes through the gate
    /// like a change (plan mode and read-only steps refuse it, ask mode
    /// asks). The agents' supervisor then starts or queues it.
    fn start_agent(&mut self, args: &Value, step: &ModelStep, run: &mut Run<'_>) -> Outcome {
        let task = args.get("task").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let read_only = args.get("read_only").and_then(Value::as_bool).unwrap_or(false);
        let flow = match (args.get("flow").and_then(Value::as_str).unwrap_or("chat"), read_only) {
            _ if task.is_empty() => return Outcome::failed("Give the agent a task."),
            ("chat", true) => "explore",
            ("chat", false) => "chat",
            ("review", _) => "review",
            ("fix", false) => "fix",
            ("fix", true) => return Outcome::failed("A fix changes files; it cannot be read-only."),
            (other, _) => return Outcome::failed(format!("No flow `{other}` for an agent: chat, review or fix.")),
        };
        if !matches!(flow, "explore" | "review") {
            let spec = crate::tools::ToolSpec {
                name: "start_agent".into(),
                label: "Agent".into(),
                description: String::new(),
                parameters: Value::Null,
                effect: Effect::Change,
                subject: Some("task".into()),
            };
            let title = format!("Agent({flow}: {task})");
            let log = &mut run.log;
            let mut write = |e: &Event| log.write(e);
            let mut asker = Asker {
                io: &mut *self.io,
                permissions: &mut *self.permissions,
                next_id: &mut run.next_id,
                waited: &mut run.waited,
                read_only: step.read_only,
                scope: self.unit,
                access: &mut *self.access,
                interrupt: self.interrupt,
                root: &self.config.root,
                log: &mut write,
            };
            if let crate::tools::Admission::Refuse(why) = asker.decide(&spec, &title, args) {
                return Outcome::failed(why);
            }
        }
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::AgentRequested { id, flow: flow.into(), task: task.clone() });
        match self.io.answer(id) {
            crate::events::Answer::Text { text } => Outcome::done(
                format!(
                    "Started agent {text} ({flow}: {task}). It runs in the background and shows in the tray; read how it ended with agent_result {{\"id\": {text}}}."
                ),
                crate::tools::ToolView::Summary(format!("agent {text} started")),
            ),
            crate::events::Answer::No { say } => Outcome::failed(say.unwrap_or_else(|| "No agent was started.".into())),
            _ => Outcome::failed("No agents here: nothing was started."),
        }
    }

    fn agent_result(&mut self, args: &Value, run: &mut Run<'_>) -> Outcome {
        let Some(agent) = args.get("id").and_then(Value::as_u64).and_then(|a| u32::try_from(a).ok()) else {
            return Outcome::failed("Give the agent's id.");
        };
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::AgentResultAsked { id, agent });
        match self.io.answer(id) {
            crate::events::Answer::Text { text } => {
                Outcome::done(text, crate::tools::ToolView::Summary(format!("agent {agent}")))
            }
            _ => Outcome::failed("No agents here."),
        }
    }

    fn gated_call(&mut self, call: &ToolCall, step: &ModelStep, run: &mut Run<'_>) -> Outcome {
        let log = &mut run.log;
        let mut write = |e: &Event| log.write(e);
        let mut asker = Asker {
            io: &mut *self.io,
            permissions: &mut *self.permissions,
            next_id: &mut run.next_id,
            waited: &mut run.waited,
            read_only: step.read_only,
            scope: self.unit,
            access: &mut *self.access,
            interrupt: self.interrupt,
            root: &self.config.root,
            log: &mut write,
        };
        self.tools.call(call, &step.tools, &mut asker, &mut run.context)
    }
}

fn read_outcome(spec: Option<(Effect, &str)>, args: &Value, outcome: &Outcome, run: &mut Run<'_>) {
    if outcome.refused {
        return;
    }
    match spec {
        Some((Effect::Change, _)) if outcome.ok => {
            // The files changed: reading them again is no loop.
            run.seen_calls.clear();
            run.facts.set("edit.applied");
            run.facts.changed();
            run.facts.count("edits", 1);
            run.facts.put("since_edit", 0);
        }
        Some((Effect::Change, _)) => run.facts.set("edit.refused"),
        Some((Effect::Execute, "shell")) => {
            let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim();
            // Only the check itself says whether the check passes: the
            // configured one run word for word, or — where none is
            // configured — a command that looks like one.
            let is_the_check = match run.check.as_deref() {
                Some(check) => command == check.trim(),
                None => super::harness::check::is_check_command(command),
            };
            if is_the_check {
                run.facts.checked(outcome.ok);
                run.facts.count("checks", 1);
            } else {
                if !outcome.ok && super::harness::check::is_check_command(command) {
                    run.facts.set("shell.tests_failed");
                }
                if !crate::tools::read_only::is_read_only(command) {
                    // It may have changed files: the last check no longer holds.
                    run.facts.changed();
                    if outcome.ok {
                        // A command that did something is progress, like an edit.
                        run.facts.put("since_edit", 0);
                        if OPERATION_PROGRAMS.contains(&command.split_whitespace().next().unwrap_or_default()) {
                            run.facts.set("task.operation");
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

const DIAGNOSTICS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
const DIAGNOSTIC_LINES: usize = 20;

impl Engine<'_> {
    /// The edited file's errors from its language's fastest check, if any.
    fn diagnose(&mut self, path: &str) -> Option<String> {
        let root = self.config.root.clone();
        let has = |tool: &str| {
            crate::process::run(
                crate::process::shell(&format!("command -v {tool}"), &root),
                std::time::Duration::from_secs(5),
                &crate::interrupt::Interrupt::default(),
            )
            .is_ok_and(|o| o.success())
        };
        let command = super::harness::diagnostics::command_for(&root, path, &has)?;
        let out =
            crate::process::run(crate::process::shell(&command, &root), DIAGNOSTICS_TIMEOUT, self.interrupt).ok()?;
        if out.ended == crate::process::Ended::TimedOut {
            return Some(format!("(`{command}` took too long; no diagnostics)"));
        }
        let errors = super::harness::diagnostics::about(&out.text, path, DIAGNOSTIC_LINES);
        if out.success() || errors.is_empty() {
            return Some(format!("`{command}`: no errors in {path}."));
        }
        Some(format!("`{command}` reports in {path}:\n{}", errors.join("\n")))
    }
}

/// Programs whose commands make the work an operation (version control, a
/// build, an install) when the model runs them to change something.
const OPERATION_PROGRAMS: &[&str] =
    &["git", "make", "npm", "pnpm", "yarn", "npx", "cargo", "docker", "pip", "pip3", "brew", "go", "uv", "poetry"];

/// Search outputs kept whole; older ones become one-line stubs.
const KEPT_SEARCHES: usize = 2;

/// The most tokens a reply cut off at its limit is given when asked again.
const MOST_ANSWER_TOKENS: u32 = 16_384;

/// The names in a list of tool schemas.
fn tools_of(schemas: &Value) -> Vec<String> {
    schemas.as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str().map(String::from)).collect()
}

/// A call's name and arguments, the same however the JSON was spaced.
fn signature(call: &ToolCall, args: &Value) -> String {
    format!("{}:{args}", call.name)
}
