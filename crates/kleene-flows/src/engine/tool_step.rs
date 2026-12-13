//! Tool execution: permission gates, write leases, effects and diagnostics.
use super::model_step::tools_of;
use super::{Engine, Run};
use crate::events::Event;
use crate::flow::ModelStep;
use crate::gate::Asker;
use crate::model::ToolCall;
use crate::tools::{Effect, Outcome};
use serde_json::Value;
use std::collections::BTreeMap;

/// Output shorter than this says too little to tell a repeat by (`(no
/// output)`, one path).
const SAME_OUTPUT_FROM: usize = 200;

/// The same search this many times is going round in circles.
const SAME_SEARCH_FROM: u32 = 3;

/// What a read-only command looks for: its first program and that program's
/// first operand (`grep` and its pattern, `cat` and its file). `None` for a
/// command that is not read-only or has no operand.
fn search_of(command: &str) -> Option<String> {
    if !crate::tools::read_only::is_read_only(command) {
        return None;
    }
    let parts = crate::tools::read_only::parts(command)?;
    let first = parts.iter().find(|words| words.first().is_some_and(|program| program != "cd"))?;
    let operand = first[1..].iter().find(|w| !w.starts_with('-') && !w.chars().all(|c| c.is_ascii_digit()))?;
    // `sed -n 1,80p file` reads another part of the file each time.
    (first[0] != "sed").then(|| format!("{} {operand}", first[0]))
}

/// What the model is told of a call it made before.
pub(super) const REPEATED: &str = "You made this exact call before; its result is above.";

/// Questions one request may put to the person.
const MOST_QUESTIONS: u32 = 2;

impl Engine<'_> {
    /// One tool call, start to end; returns what the model is told.
    pub(super) fn call_tool(&mut self, call: &ToolCall, step: &ModelStep, run: &mut Run<'_>) -> String {
        let title = self.tools.title(call);
        run.stats.tool_calls += 1;
        let args = call.args();
        if !call.name.contains("__") && !run.seen_calls.insert(signature(call, &args)) {
            run.facts.set("loop.detected");
            run.facts.count("loops", 1);
            // (`repeats`, the one loop that is certain — replies of only such calls, several running — is
            // counted by the reply.)
            return REPEATED.into();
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
        let observes_shell = call.name == "shell"
            && !crate::tools::read_only::is_read_only(command)
            && run.check.as_deref().is_none_or(|check| command.trim() != check.trim());
        let source_before =
            observes_shell.then(|| crate::artifacts::snapshot::Snapshot::capture(&self.config.root).ok()).flatten();
        run.context.new_source = None;
        let mut outcome = match call.name.as_str() {
            "list_clients" if step.tools.iter().any(|t| t == "list_clients") => {
                let schemas = self.tools.schemas(&["*__*".into()]);
                Outcome::done(
                    schemas.to_string(),
                    crate::tools::ToolView::Summary(format!("{} MCP tools", schemas.as_array().map_or(0, Vec::len))),
                )
            }
            "start_agent" => self.start_agent(&args, step, run),
            "workflow" => self.workflow(&args),
            "agent_result" => self.agent_result(&args, run),
            "ask" if step.tools.iter().any(|t| t == "ask") => self.ask_person(&args, run),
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
        if !outcome.ok {
            run.facts.set("tool.failed");
        }
        if outcome.ok
            && !call.name.contains("__")
            && spec.as_ref().is_some_and(|s| matches!(s.effect, Effect::Observe | Effect::Change))
            && let Some(path) = args.get("path").and_then(Value::as_str)
        {
            outcome.for_model.push_str(&self.instructions_near(path, run));
        }
        // The same output a second time, with nothing changed in between, is
        // looking that finds nothing new, however the call was worded (`sed`
        // over the lines `read` showed, a grep with one more filter).
        let looks = spec.as_ref().is_some_and(|s| s.effect == Effect::Observe)
            || (call.name == "shell" && crate::tools::read_only::is_read_only(command));
        if looks
            && outcome.ok
            && !call.name.contains("__")
            && outcome.for_model.len() >= SAME_OUTPUT_FROM
            && !run.seen_calls.insert(format!("output:{}", outcome.for_model))
        {
            run.facts.set("loop.detected");
            run.facts.count("loops", 1);
            outcome.for_model.push_str("\nThis is the same output an earlier call gave: it adds nothing. Use what you have, or look for what is actually missing.");
        } else if call.name == "shell"
            && let Some(search) = search_of(command)
        {
            // The same search worded a little differently each time (one more
            // filter, another `head`) is the same question asked again.
            let times = (1..=u32::MAX).find(|n| run.seen_calls.insert(format!("search:{search}:{n}"))).unwrap_or(1);
            if times >= SAME_SEARCH_FROM {
                run.facts.set("loop.detected");
                run.facts.count("loops", 1);
                outcome.for_model.push_str(&format!("\nYou have now run this search {times} times with small changes; the earlier results are above. Asking it again will not say more: decide from what you have, or answer."));
            }
        }
        if run.context.new_source == Some(false) {
            run.facts.set("loop.detected");
            run.facts.count("loops", 1);
            outcome.for_model.push_str("\nThese source lines were already inspected at this revision. This read adds no evidence; resolve the current question or identify the missing input.");
        } else if run.context.new_source == Some(true) {
            run.facts.put("loops", 0);
        }
        if call.name == "report_findings" && outcome.ok && run.context.findings.is_some() {
            run.facts.set("review.reported");
            if let Some(findings) = &run.context.findings {
                run.summary = Some(if findings.entries.is_empty() {
                    "No actionable findings.".into()
                } else {
                    findings
                        .entries
                        .iter()
                        .map(|f| {
                            format!(
                                "{}:{} [{:?}] {}",
                                f.proposal.path, f.proposal.line, f.proposal.severity, f.proposal.message
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                });
            }
        }
        if call.name == "propose_check" && outcome.ok && run.context.proposed_check.is_some() {
            run.facts.set("check.proposed");
        }
        if call.name == "plan_work" && outcome.ok {
            run.facts.set("work.planned");
        }
        if call.name == "assess_result" && !outcome.ok {
            run.facts.count("loops", 1);
        }
        if call.name == "assess_result" && outcome.ok {
            use crate::tools::builtin::workflow::Decision;
            run.facts.put("loops", 0);
            if let Some(report) = &run.context.investigation.report {
                run.facts.set(match report.outcome {
                    Decision::Continue => "work.continue",
                    Decision::Experiment => "work.experiment",
                    Decision::Done => "work.done",
                    Decision::Blocked => "work.blocked",
                });
                run.summary = Some(outcome.for_model.clone());
            }
        }
        read_outcome(spec.as_ref().map(|s| (s.effect, s.name.as_str())), &args, &outcome, run);
        // (Tests the work wrote are tried against small mistakes: known by the files changed, not by the request's
        // words.)
        let is_test = |path: &str| self.config.languages.for_path(path).is_some_and(|l| l.is_test_file(path));
        if outcome.ok
            && !outcome.refused
            && spec.as_ref().is_some_and(|s| s.effect == Effect::Change)
            && args.get("path").and_then(Value::as_str).is_some_and(is_test)
        {
            run.facts.set("task.tests");
        }
        // A shell write is progress only when source bytes actually changed.
        // Capture after protected files are restored. Even a failed command may
        // have made a partial change; it invalidates the previous verification.
        if let Some(before) = source_before
            && let Ok(after) = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
        {
            let patch = crate::workspace::Patch::between(&before, &after);
            if !patch.changes.is_empty() {
                for (path, change) in &patch.changes {
                    let prior = match &change.before {
                        Some(entry) => match String::from_utf8(entry.bytes.clone()) {
                            Ok(text) => Some(text),
                            Err(_) => continue,
                        },
                        None => None,
                    };
                    run.changes.record_before(path, prior);
                    run.conversation.forget_reads_of(path);
                    if is_test(path) {
                        run.facts.set("task.tests");
                    }
                }
                run.seen_calls.clear();
                run.facts.set("edit.applied");
                run.facts.changed();
                run.facts.count("edits", 1);
                run.facts.put("since_edit", 0);
            }
        }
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
        if !run.context.investigation.steps.is_empty()
            && !matches!(call.name.as_str(), "plan_work" | "assess_result" | "todo" | "list_clients")
        {
            for_model = format!("Observation call_id: {}\nTool: {}\n{}", call.id, call.name, for_model);
            run.context.investigation.observations.push(crate::tools::builtin::workflow::Observation {
                id: call.id.clone(),
                tool: call.name.clone(),
                effect: if outcome.refused {
                    Effect::Observe
                } else {
                    spec.as_ref().map_or(Effect::Observe, |s| s.effect)
                },
                ok: outcome.ok,
                text: for_model.clone(),
            });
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
            scope: self.unit.map(|u| u.files.as_slice()),
            access: &mut *self.access,
            interrupt: self.interrupt,
            root: &self.config.root,
            log: &mut write,
        };
        asker.admits_silently(&spec, args)
    }

    pub(super) fn authorize_patch(
        &mut self,
        patch: &crate::workspace::Patch,
        run: &mut Run<'_>,
    ) -> Result<(), super::Stop> {
        let spec =
            self.tools.find("write").cloned().ok_or_else(|| super::Stop::Stuck("No file publication tool".into()))?;
        for (path, change) in &patch.changes {
            if crate::workspace::paths::is_protected(path, &self.config.protect) {
                return Err(super::Stop::Stuck(format!("Merge cannot change protected file {path}")));
            }
            let args = serde_json::json!({"path":path,"content":change.after.as_ref().map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default()});
            let log = &mut run.log;
            let mut write = |e: &Event| log.write(e);
            let mut asker = Asker {
                io: &mut *self.io,
                permissions: &mut *self.permissions,
                next_id: &mut run.next_id,
                waited: &mut run.waited,
                read_only: false,
                scope: self.unit.map(|u| u.files.as_slice()),
                access: &mut *self.access,
                interrupt: self.interrupt,
                root: &self.config.root,
                log: &mut write,
            };
            if !matches!(
                crate::tools::Gate::admit(&mut asker, &spec, &format!("Merge({path})"), &args),
                crate::tools::Admission::Allow
            ) {
                return Err(super::Stop::Stuck(format!("Publication not permitted for {path}")));
            }
        }
        Ok(())
    }

    /// The files the `--protect` globs hold, with their bytes.
    pub(super) fn protected_files(&self) -> BTreeMap<String, Vec<u8>> {
        let root = &self.config.root;
        let named = super::samples::walk(root, root)
            .into_iter()
            .filter(|f| self.config.protect.iter().any(|g| crate::workspace::paths::glob_match(g, f)))
            .collect::<Vec<_>>();
        // What the repository ignores is output (a build's test reports under
        // `build/…/test/`), not an input a check must leave alone.
        let ignored = ignored_by_git(root, &named);
        named
            .into_iter()
            .filter(|f| !ignored.contains(f))
            .filter_map(|f| std::fs::read(root.join(&f)).ok().map(|bytes| (f, bytes)))
            .collect()
    }

    /// Puts protected files back as they were before a command, and removes
    /// files it created where the globs allow no change; what it undid.
    pub(super) fn undo_protected(&self, before: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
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
    /// only reads (a read-only chat runs the `spike` flow, a review) starts
    /// without a question; one that may change files goes through the gate
    /// like a change (plan mode and read-only steps refuse it, ask mode
    /// asks). The agents' supervisor then starts or queues it.
    /// One of kleene's workflows, run for the model by whoever runs the engine ([`Io::helper`]).
    fn workflow(&mut self, args: &Value) -> Outcome {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let (flow, task) = (text("flow"), text("task"));
        if flow.is_empty() || task.is_empty() {
            return Outcome::failed("Give the workflow's flow and its task.");
        }
        let publish = args.get("publish").and_then(Value::as_bool).unwrap_or(false);
        match self.io.helper(&flow, &task, publish) {
            Some(Ok(account)) => {
                Outcome::done(account, crate::tools::ToolView::Summary(format!("{flow} workflow done")))
            }
            Some(Err(why)) => Outcome::failed(why),
            None => Outcome::failed("No workflow can be run from here: do the work with your tools."),
        }
    }

    fn start_agent(&mut self, args: &Value, step: &ModelStep, run: &mut Run<'_>) -> Outcome {
        let task = args.get("task").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let read_only = args.get("read_only").and_then(Value::as_bool).unwrap_or(false);
        let flow = match (args.get("flow").and_then(Value::as_str).unwrap_or("chat"), read_only) {
            _ if task.is_empty() => return Outcome::failed("Give the agent a task."),
            ("chat", true) | ("spike", _) => "spike",
            ("implement", false) => "implement",
            ("chat", false) => "chat",
            ("review", _) => "review",
            ("fix", false) => "fix",
            ("fix", true) => return Outcome::failed("A fix changes files; it cannot be read-only."),
            (other, _) => {
                return Outcome::failed(format!(
                    "No flow `{other}` for an agent: chat, spike, review, fix or implement."
                ));
            }
        };
        if !matches!(flow, "spike" | "review") {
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
                scope: self.unit.map(|u| u.files.as_slice()),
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

    /// The model's question to the person, answered in the same turn. A
    /// run asks little: a question is for a fork in the work, not for each step.
    fn ask_person(&mut self, args: &Value, run: &mut Run<'_>) -> Outcome {
        let question = args.get("question").and_then(Value::as_str).unwrap_or_default().trim();
        if question.is_empty() {
            return Outcome::failed("Give `question`.");
        }
        if run.asked >= MOST_QUESTIONS {
            return Outcome::failed(
                "You have asked enough for this request. Decide with what you have and say what you assumed.",
            );
        }
        let options: Vec<&str> = args
            .get("options")
            .and_then(Value::as_array)
            .map(|all| all.iter().filter_map(Value::as_str).map(str::trim).filter(|o| !o.is_empty()).collect())
            .unwrap_or_default();
        let mut shown = question.to_string();
        for (i, option) in options.iter().enumerate() {
            shown.push_str(&format!("\n  {}. {option}", i + 1));
        }
        if !options.is_empty() {
            shown.push_str("\n(a number, or your own words)");
        }
        run.asked += 1;
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::PersonAsked { id, question: shown });
        let since = std::time::Instant::now();
        let answer = self.io.answer(id);
        run.waited += since.elapsed();
        let crate::events::Answer::Text { text } = answer else {
            return Outcome::failed("The person did not answer. Take the most likely reading and say which you took.");
        };
        let text = text.trim();
        if text.is_empty() {
            return Outcome::failed("The person did not answer. Take the most likely reading and say which you took.");
        }
        // A bare number picks an option.
        let chosen = text.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| options.get(i));
        let said = chosen.map_or(text, |option| option);
        Outcome::done(
            format!(
                "The person answered: {said}\nIf this says how they want such requests read from now on, keep it with memory_add (block `human` for how they work, `project` for this repository)."
            ),
            crate::tools::ToolView::Summary(said.to_string()),
        )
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
        if call.name.contains("__") && self.tools.find(&call.name).is_some_and(|s| s.effect != Effect::Observe) {
            let observations = &run.context.investigation.observations;
            if let Some(last) = observations.iter().rposition(|o| o.tool.contains("__") && o.effect != Effect::Observe)
                && !observations[last].ok
                && !observations[last + 1..]
                    .iter()
                    .any(|o| o.tool.contains("__") && o.ok && o.effect == Effect::Observe)
            {
                return Outcome::refused(
                    "The previous mutation has uncertain effect. Reconcile the actual service state with a successful read before another mutation.",
                );
            }
        }
        let log = &mut run.log;
        let mut write = |e: &Event| log.write(e);
        let mut asker = Asker {
            io: &mut *self.io,
            permissions: &mut *self.permissions,
            next_id: &mut run.next_id,
            waited: &mut run.waited,
            read_only: step.read_only,
            scope: self.unit.map(|u| u.files.as_slice()),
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
                    if outcome.ok && run.facts.flag("task.operation") {
                        // Commands are the result of an operation task. In a
                        // coding task, running another scratch snippet is not
                        // progress toward changing the requested file.
                        run.facts.put("since_edit", 0);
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
        let command = self.config.languages.for_path(path)?.diagnostics(&root, path, &has)?;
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
/// A call's name and arguments, the same however the JSON was spaced.
fn signature(call: &ToolCall, args: &Value) -> String {
    format!("{}:{args}", call.name)
}

/// Those of `paths` the repository's ignore rules cover; none where there
/// is no repository.
fn ignored_by_git(root: &std::path::Path, paths: &[String]) -> std::collections::BTreeSet<String> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    if paths.is_empty() {
        return std::collections::BTreeSet::default();
    }
    let Ok(mut git) = Command::new("git")
        .current_dir(root)
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return std::collections::BTreeSet::default();
    };
    // Written from another thread: git answers while it still reads.
    let input = paths.join("\0");
    let writer = git.stdin.take().map(|mut stdin| std::thread::spawn(move || stdin.write_all(input.as_bytes())));
    let output = git.wait_with_output();
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    output.map_or_else(
        |_| std::collections::BTreeSet::default(),
        |o| String::from_utf8_lossy(&o.stdout).split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect(),
    )
}

impl Engine<'_> {
    /// The instruction files of the folders from the root down to `path` that the model has not been given
    /// yet (`AGENTS.md`, `CLAUDE.md` and the like, with their imports), as text to follow a tool's result:
    /// a folder's rules reach the model when it first opens a file there, as in Claude Code.
    fn instructions_near(&mut self, path: &str, run: &mut Run<'_>) -> String {
        let Ok((path, _)) = crate::workspace::paths::contained(&self.config.root, path) else { return String::new() };
        let new: Vec<(String, String)> =
            crate::instructions::beside(&self.config.root, &[path], &self.config.instructions)
                .into_iter()
                .filter(|(file, _)| run.instructions_given.insert(file.clone()))
                .collect();
        if new.is_empty() {
            return String::new();
        }
        let names: Vec<&str> = new.iter().map(|(file, _)| file.as_str()).collect();
        let text = format!("Instructions: {}", names.join(", "));
        self.emit(run, Event::Note { tone: crate::events::Tone::Info, text });
        format!(
            "\n\n# Instructions for this folder\n\nThese apply to the files in their folder and below: follow them there.\n\n{}",
            crate::instructions::parts(&new, self.config.budget.instructions_chars)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ignored_by_git, search_of};

    #[test]
    fn what_the_repository_ignores_is_told_from_what_it_tracks() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["build/test-results/test/a.xml".to_string(), "src/test/a.kt".to_string()];
        assert!(ignored_by_git(tmp.path(), &paths).is_empty(), "no repository ignores nothing");
        std::process::Command::new("git").current_dir(tmp.path()).args(["init", "-q"]).output().unwrap();
        std::fs::write(tmp.path().join(".gitignore"), "build/\n").unwrap();
        assert_eq!(ignored_by_git(tmp.path(), &paths).into_iter().collect::<Vec<_>>(), [paths[0].clone()]);
    }

    #[test]
    fn a_search_is_its_program_and_what_it_looks_for() {
        let known = Some("grep known(".to_string());
        assert_eq!(search_of(r#"grep -rn "known(" app/src tests | head -20"#), known);
        assert_eq!(search_of(r#"cd app && grep -rn -A 15 "known(" src --include=*.rs | grep -v "pub fn""#), known);
        assert_eq!(search_of("cat app/src/ui/translate.rs").as_deref(), Some("cat app/src/ui/translate.rs"));
        assert_eq!(search_of("sed -n 1,80p app/src/service/i18n/mod.rs"), None, "another part of a file");
        assert_eq!(search_of("python3 check.py"), None, "not a read-only command");
        assert_eq!(search_of("ls"), None);
    }
}
