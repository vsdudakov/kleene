//! The engine: runs a flow. Each state's step runs, its facts are read by
//! the rules, the first rule that holds picks the next state, until `done`
//! or `stuck`. The engine knows nothing of a terminal: it emits events.

mod changes;
pub mod harness;
pub(crate) mod io;
mod log;
mod model_step;
pub mod pipeline;
mod samples;
mod tool_step;

pub use io::{Added, Io, Permissions, WriteAccess};

use crate::code_index::CodeIndex;
use crate::config::Config;
use crate::conversation::Conversation;
use crate::events::{Event, RunResult, Stats, Status, Tone};
use crate::flow::facts::Facts;
use crate::flow::{Flow, Library, Step, Target};
use crate::interrupt::Interrupt;
use crate::memory::MemoryStore;
use crate::model::{Effort, Model};
use crate::tools::{CallContext, ToolRegistry};
use changes::Changes;
use harness::CheckRun;
use log::RunLog;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Everything a run uses, borrowed from its session.
pub struct Engine<'a> {
    pub model: &'a dyn Model,
    pub tools: &'a mut ToolRegistry,
    pub index: &'a dyn CodeIndex,
    /// Memory as it was when the run started.
    pub memory: &'a MemoryStore,
    pub library: &'a Library,
    pub config: &'a Config,
    pub io: &'a mut dyn Io,
    pub permissions: &'a mut Permissions,
    pub interrupt: &'a Interrupt,
    /// The files of the unit this run is, when it is one: it changes only
    /// these and never splits again.
    pub unit: Option<&'a crate::split::Unit>,
    pub access: &'a mut dyn WriteAccess,
}

/// Whether a run's result is to be posted where others read it (a review's report, as a comment on its
/// pull request).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Publish {
    /// Not asked for.
    #[default]
    No,
    /// The request asks for its result to be posted.
    Asked,
    /// Asked after the result was given: this report, kept from the review that gave it, is posted, and
    /// nothing is reviewed again.
    Kept(String),
}

/// Why a step ends the run early.
#[derive(Debug)]
pub(crate) enum Stop {
    Cancelled,
    Failed(String),
    Stuck(String),
}

/// One run's state.
pub(crate) struct Run<'c> {
    pub stage: String,
    pub read_only: bool,
    /// Review drafts are private until the final report passes the harness.
    pub reviewing: bool,
    /// Why a reviewed pull request's source is not this checkout, if it is not:
    /// then no local context is gathered.
    pub no_source: Option<String>,
    /// The instruction files that speak for the reviewed files and are not in the system prompt
    /// (`CLAUDE.md`, `AGENTS.md` and the like, beside the changed files or in a pull request's own
    /// repository): `(path, text)`.
    pub instructions: Vec<(String, String)>,
    /// What the review is told of the system prompt's project instructions when they are another
    /// repository's than the reviewed change's.
    pub instructions_note: Option<&'static str>,
    /// Instruction files below the root the model has been given in this run (paths from the root), so a
    /// folder's are given once, the first time a file in it is opened.
    pub instructions_given: BTreeSet<String>,
    /// Messages the person added while the run worked that no model call has read yet.
    pub unheard: Vec<String>,
    pub review_report: Option<String>,
    /// The files a review of named code is to cover, fixed before any is left out (for space, size or a
    /// review that did not finish), and those it did cover: the report says the one against the other.
    pub expected: Vec<String>,
    pub reviewed: BTreeSet<String>,
    pub review_context: harness::review_context::ReviewContext,
    pub pipeline: Option<pipeline::Pipeline>,
    pub id: String,
    pub task: String,
    /// The pull request the request names by its link, when it is this run's change: never in a unit, and
    /// never in a self-review, which reviews the change kleene made here (its request carries the task's
    /// text, link and all, and the pull request's diff is the change kleene has just fixed).
    pub pull: Option<(String, u64, String)>,
    pub check: Option<String>,
    pub additional_check: Option<crate::process::probe::CheckCommand>,
    pub conversation: &'c mut Conversation,
    pub facts: Facts,
    pub last_check: Option<CheckRun>,
    pub check_before_edit: Option<CheckRun>,
    pub changes: Changes,
    pub seen_calls: BTreeSet<String>,
    /// Questions the model has put to the person in this run.
    pub asked: u32,
    pub told: BTreeSet<String>,
    pub note: Option<String>,
    pub effort: Option<Effort>,
    /// The next model call must call a tool (a rule said so).
    pub require_tool: bool,
    pub stats: Stats,
    pub summary: Option<String>,
    pub context: CallContext,
    pub log: RunLog,
    pub next_id: u64,
    /// Time spent waiting for the person's answers.
    pub waited: Duration,
    /// A message harness steps build up for the next model call.
    pub draft: Option<String>,
    /// The changes under review, as shown to the model.
    pub diff: Vec<harness::diff::FileDiff>,
    /// Complete immutable input, including hunks omitted from a single prompt.
    pub all_diff: Vec<harness::diff::FileDiff>,
    /// What the units of a split came to.
    pub children: Vec<(crate::split::Unit, RunResult)>,
}

impl Engine<'_> {
    /// Runs `flow` on `task`, appending to `conversation`.
    pub fn run(&mut self, flow: &Flow, conversation: &mut Conversation, task: &str) -> RunResult {
        self.run_with_intent(flow, conversation, task, None, Publish::No)
    }

    /// Automatic routing supplies intent separately from the original request.
    pub fn run_with_intent(
        &mut self,
        flow: &Flow,
        conversation: &mut Conversation,
        task: &str,
        intent: Option<crate::config::TaskIntent>,
        publish: Publish,
    ) -> RunResult {
        let started = Instant::now();
        let id = run_id(&flow.name);
        let bounded = self.interrupt.clone();
        let mut context = CallContext::new(bounded.clone());
        context.investigation.experiments =
            flow.states.values().any(|s| matches!(s, Step::Model(m) if m.tools.iter().any(|t| t == "experiment")));
        context.shown = std::mem::take(&mut conversation.shown);
        let pipeline = flow.pipeline.clone().map(|p| {
            let mut pipeline = pipeline::Pipeline::new(p, id.clone(), task.trim() != crate::flow::CHECK_ONLY_TASK);
            pipeline.evidence.protected.clone_from(&self.config.protect);
            pipeline
        });
        let mut run = Run {
            stage: String::new(),
            read_only: flow
                .states
                .values()
                .filter_map(|s| if let Step::Model(m) = s { Some(m) } else { None })
                .all(|m| m.read_only),
            reviewing: flow.states.values().any(|s| matches!(s, Step::Harness(crate::flow::Harness::Audit))),
            no_source: None,
            instructions: Vec::new(),
            instructions_note: None,
            instructions_given: BTreeSet::new(),
            unheard: Vec::new(),
            review_report: None,
            expected: Vec::new(),
            reviewed: BTreeSet::new(),
            review_context: harness::review_context::ReviewContext::default(),
            pipeline,
            log: RunLog::open(self.config.runs_dir.as_deref(), &id),
            id,
            task: task.to_string(),
            pull: harness::review::named_pull(task).filter(|_| self.unit.is_none() && flow.name != "self-review"),
            check: self.config.check.clone(),
            additional_check: None,
            conversation,
            facts: Facts::default(),
            last_check: None,
            check_before_edit: None,
            changes: Changes::default(),
            seen_calls: BTreeSet::new(),
            asked: 0,
            told: BTreeSet::new(),
            note: None,
            effort: None,
            require_tool: false,
            stats: Stats::default(),
            summary: None,
            context,
            next_id: 0,
            waited: Duration::ZERO,
            draft: None,
            diff: Vec::new(),
            all_diff: Vec::new(),
            children: Vec::new(),
        };
        let asked = task.trim();
        run.facts.set_if("task.asked", !asked.is_empty() && asked != crate::flow::CHECK_ONLY_TASK);
        // (What the work is, is the reading's word, or the named workflow's file's: never a word of the request.)
        // (The general loop's own file says nothing of the request: what it was asked is unknown, not a question.)
        let intent = intent.or_else(|| {
            if flow.name == crate::session::CHAT {
                return None;
            }
            self.library.catalog().into_iter().find(|e| e.name == flow.name).and_then(|e| match e.intent.as_deref() {
                Some("change") => Some(crate::config::TaskIntent::Change),
                Some("operation") => Some(crate::config::TaskIntent::Operation),
                Some("read") => Some(crate::config::TaskIntent::Read),
                _ => None,
            })
        });
        let changes = intent == Some(crate::config::TaskIntent::Change);
        let operation = intent == Some(crate::config::TaskIntent::Operation);
        run.facts.set_if("task.read", intent == Some(crate::config::TaskIntent::Read));
        run.facts.set_if("task.changes", changes);
        run.facts.set_if("check.given", run.check.is_some());
        run.facts.set_if("task.operation", operation);
        // (Whether the result is to be posted is the chooser's reading of the request, never a word in it.)
        run.facts.set_if("task.publish", publish != Publish::No && self.unit.is_none());
        if let Publish::Kept(report) = publish {
            run.review_report = Some(report);
        }
        let started_event = Event::RunStarted { run: run.id.clone(), flow: flow.name.clone() };
        self.emit(&mut run, started_event);
        let (mut status, mut reason) = Engine {
            model: self.model,
            tools: &mut *self.tools,
            index: self.index,
            memory: self.memory,
            library: self.library,
            config: self.config,
            io: &mut *self.io,
            permissions: &mut *self.permissions,
            interrupt: &bounded,
            unit: self.unit,
            access: &mut *self.access,
        }
        .walk(flow, &mut run);
        if bounded.remaining().is_some_and(|r| r.is_zero()) && !self.interrupt.is_raised() {
            status = Status::Stuck;
            reason = Some("pipeline task deadline exhausted".into());
        }
        if !run.unheard.is_empty() && status == Status::Cancelled {
            // (The person stopped the run: what they had added is not sent on its own as the next request —
            // they say again what they still want, and it is not answered twice.)
            let texts = std::mem::take(&mut run.unheard);
            let text = format!("Not sent, the run was stopped: {}", texts.join(" · "));
            self.emit(&mut run, Event::Note { tone: Tone::Info, text });
        } else if !run.unheard.is_empty() {
            // (Added after the last model call: no model read them. They are asked next, in order.)
            self.io.unheard(std::mem::take(&mut run.unheard));
        }
        run.stats.elapsed_ms = started.elapsed().saturating_sub(run.waited).as_millis() as u64;
        run.conversation.shown = std::mem::take(&mut run.context.shown);
        let result = RunResult {
            stop: None,
            run: run.id.clone(),
            flow: flow.name.clone(),
            status,
            reason,
            summary: run.summary.clone().unwrap_or_default(),
            answer: if run.reviewing {
                run.review_report.clone().unwrap_or_default()
            } else if run.stats.model_calls > 0 {
                run.conversation.last_answer().unwrap_or_default().trim().to_string()
            } else {
                String::new()
            },
            findings: run.context.findings.clone(),
            checks: run
                .pipeline
                .as_ref()
                .filter(|p| {
                    p.evidence.base_run.is_some() || p.policy.acceptance != crate::flow::pipeline::Acceptance::Repair
                })
                .and_then(|p| p.spec().ok().cloned())
                .into_iter()
                .collect(),
            patch: None,
            files_changed: run.changes.changed(&self.config.root).into_iter().map(|(p, _, _)| p).collect(),
            before: run.changes.originals().clone(),
            stats: run.stats,
        };
        // Kept only on independent success: the configured check passed after
        // the run's last change (a change forgets the last check). A record
        // that cannot be kept is said before the run's end and changes nothing
        // of its status.
        if result.status == Status::Done
            && run.stats.model_calls > 0
            && run.check.is_some()
            && run.facts.flag("check.passes")
            && let Err(why) = self.keep_trajectory(flow, &run)
        {
            let text = format!("The run's trajectory was not saved: {why}");
            self.emit(&mut run, Event::Note { tone: Tone::Warning, text });
        }
        self.emit(&mut run, Event::RunFinished { result: result.clone() });
        result
    }

    /// A finished run's conversation and tools, one JSON file in
    /// `<runs dir>/../trajectories/`, in the chat format fine-tuning reads:
    /// the record of a run that worked, for training a model on it later.
    fn keep_trajectory(&self, flow: &Flow, run: &Run<'_>) -> Result<(), String> {
        let Some(dir) = self.config.runs_dir.as_deref().and_then(std::path::Path::parent) else { return Ok(()) };
        let mut offered: Vec<String> = Vec::new();
        for step in flow.states.values() {
            if let crate::flow::Step::Model(m) = step {
                offered.extend(m.tools.iter().cloned());
            }
        }
        let record = serde_json::json!({
            "source": {"tool": "kleene", "flow": flow.name, "verified_by": run.check},
            "flow": flow.name,
            "task": run.task,
            "messages": run.conversation.messages(),
            "tools": self.tools.schemas(&offered),
            "checked": run.last_check.as_ref().map(|c| c.passes),
            "model_calls": run.stats.model_calls,
        });
        // Named by the conversation's content: the same trajectory is kept once.
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&record["messages"].to_string(), &mut hash);
        let name = format!("{:016x}.json", std::hash::Hasher::finish(&hash));
        save_trajectory(&dir.join("trajectories"), &name, &record.to_string())
    }

    /// Takes in what the person typed while the run works, as Claude Code does: at the next step, the
    /// model reads it with the conversation. A request to post a pull request's review being made is
    /// the run's own: the review is posted when it is done.
    fn hear(&mut self, run: &mut Run<'_>) {
        for added in self.io.added() {
            if added.publish && run.reviewing && run.pull.is_some() {
                run.facts.set("task.publish");
                let text = "The review will be posted as a comment on the pull request when it is done.".to_string();
                self.emit(run, Event::Note { tone: Tone::Info, text });
                continue;
            }
            run.conversation.push_user(&format!(
                "The person added while you worked (answer it at your next step, in their language, then go on): {}",
                added.text
            ));
            run.unheard.push(added.text);
        }
    }

    fn walk(&mut self, flow: &Flow, run: &mut Run<'_>) -> (Status, Option<String>) {
        let mut state = flow.start.clone();
        let mut visits: BTreeMap<String, i64> = BTreeMap::new();
        let mut last = String::new();
        let mut streak = 0;
        for _ in 0..self.config.limits.max_transitions {
            if self.interrupt.is_raised() {
                return (Status::Cancelled, None);
            }
            self.hear(run);
            let tries = visits.entry(state.clone()).or_default();
            *tries += 1;
            run.facts.put("tries", *tries);
            streak = if last == state { streak + 1 } else { 1 };
            last.clone_from(&state);
            run.facts.put("streak", streak);
            self.emit(run, Event::StateEntered { state: state.clone() });
            run.stage = format!("{}/{}", flow.name, state);
            let Some(step) = flow.states.get(&state) else {
                return (Status::Failed, Some(format!("no state `{state}`")));
            };
            if let Err(stop) = self
                .pipeline_before(step, run)
                .and_then(|()| self.step(step, run))
                .and_then(|()| self.pipeline_journal(run))
            {
                return match stop {
                    Stop::Cancelled => (Status::Cancelled, None),
                    Stop::Failed(why) => (Status::Failed, Some(why)),
                    Stop::Stuck(why) => (Status::Stuck, Some(why)),
                };
            }
            let Some(rule) = flow.next(&state, &run.facts) else {
                return (Status::Stuck, Some(format!("no rule from `{state}` holds")));
            };
            if self.interrupt.is_raised() {
                return (Status::Cancelled, None);
            }
            run.note.clone_from(&rule.note);
            run.effort = rule.effort;
            run.require_tool = rule.require_tool;
            run.facts.next_step();
            match &rule.to {
                Target::Done => {
                    if let Some(p) = &run.pipeline {
                        let checked = crate::artifacts::snapshot::Snapshot::capture(&self.config.root)
                            .map_err(|e| Stop::Stuck(e.to_string()))
                            .and_then(|s| p.success(&s));
                        if let Err(why) = checked {
                            return (Status::Stuck, Some(format!("{why:?}")));
                        }
                    }
                    return (Status::Done, None);
                }
                Target::Stuck => {
                    return (
                        Status::Stuck,
                        Some(format!("`{state}` gave up after {} model calls", run.stats.model_calls)),
                    );
                }
                Target::State(next) => state.clone_from(next),
            }
        }
        (Status::Stuck, Some(format!("more than {} steps", self.config.limits.max_transitions)))
    }

    fn step(&mut self, step: &Step, run: &mut Run<'_>) -> Result<(), Stop> {
        match step {
            Step::Harness(h) => self.harness(*h, run),
            Step::Model(m) => {
                run.context.allow_findings = m.role == crate::flow::ModelRole::Review;
                if m.role == crate::flow::ModelRole::Docs {
                    run.context.file_policy = crate::tools::FilePolicy::Documentation;
                }
                self.model_step(m, run)
            }
            Step::Person { ask } => {
                self.person(ask, run);
                Ok(())
            }
            Step::Handoff { to } => {
                let text = format!("This task needs {to}; handing it over is not built yet.");
                self.emit(run, Event::Note { tone: Tone::Warning, text: text.clone() });
                Err(Stop::Stuck(text))
            }
        }
    }

    fn person(&mut self, ask: &str, run: &mut Run<'_>) {
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::PersonAsked { id, question: ask.to_string() });
        let asked = Instant::now();
        let answer = self.io.answer(id);
        run.waited += asked.elapsed();
        let text = match answer {
            crate::events::Answer::Text { text } => text,
            _ => String::new(),
        };
        if text.trim().is_empty() {
            run.facts.set("person.declined");
        } else {
            run.conversation.tell(&text);
            run.facts.set("person.answered");
        }
    }

    pub(crate) fn emit(&mut self, run: &mut Run<'_>, event: Event) {
        run.log.write(&event);
        self.io.emit(event);
    }
}

fn run_id(flow: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{:03}-{}-{sequence}-{flow}", now.as_secs(), now.subsec_millis(), std::process::id())
}

/// Writes one trajectory as `dir/name`, whole or not at all: the text goes
/// to a temporary file beside it and is renamed. A record already there is
/// kept as it is; a file there that is not JSON (a write the disk cut short)
/// is replaced. Something of the wrong kind in the way, or a file there that
/// cannot be read, is an error, not a saved record.
fn save_trajectory(dir: &std::path::Path, name: &str, text: &str) -> Result<(), String> {
    if dir.exists() && !dir.is_dir() {
        return Err(format!("`{}` is not a directory", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("`{}` cannot be made: {e}", dir.display()))?;
    let target = dir.join(name);
    if target.is_dir() {
        return Err(format!("`{}` is a directory", target.display()));
    }
    match std::fs::read(&target) {
        Ok(kept) if serde_json::from_slice::<serde_json::Value>(&kept).is_ok() => return Ok(()),
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        // A record that is there and cannot be read may be a whole one: it is not replaced.
        Err(e) => return Err(format!("`{}` cannot be read: {e}", target.display())),
    }
    let partial = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, &target));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("`{}` cannot be written: {e}", target.display())
    })
}

#[cfg(test)]
mod trajectory_tests {
    use super::save_trajectory;

    const RECORD: &str = r#"{"task":"fix","messages":[]}"#;

    #[test]
    fn a_trajectory_is_written_whole_once_and_leaves_no_temporary_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("trajectories");
        save_trajectory(&dir, "a.json", RECORD).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.json")).unwrap(), RECORD);
        // The same conversation again keeps the record that is there.
        save_trajectory(&dir, "a.json", r#"{"task":"other"}"#).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.json")).unwrap(), RECORD);
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["a.json"]);
    }

    #[test]
    fn a_truncated_trajectory_left_by_a_failed_write_is_replaced_on_the_next_run() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("trajectories");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), &RECORD[..RECORD.len() / 2]).unwrap();
        save_trajectory(&dir, "a.json", RECORD).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.json")).unwrap(), RECORD);
    }

    #[cfg(unix)]
    #[test]
    fn a_trajectory_that_cannot_be_read_is_reported_and_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("trajectories");
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("a.json");
        std::fs::write(&target, RECORD).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&target).is_ok() {
            return; // Run as root: every file can be read.
        }
        let why = save_trajectory(&dir, "a.json", r#"{"task":"other"}"#).unwrap_err();
        assert!(why.contains("cannot be read"), "{why}");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), RECORD);
    }

    #[test]
    fn a_file_where_the_trajectories_directory_should_be_is_reported_not_taken_for_success() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("trajectories");
        std::fs::write(&dir, "not a directory").unwrap();
        let why = save_trajectory(&dir, "a.json", RECORD).unwrap_err();
        assert!(why.contains("is not a directory"), "{why}");
        assert_eq!(std::fs::read_to_string(&dir).unwrap(), "not a directory");
    }

    #[test]
    fn a_directory_where_the_trajectory_file_should_be_is_reported_not_taken_for_a_saved_record() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("trajectories");
        std::fs::create_dir_all(dir.join("a.json")).unwrap();
        let why = save_trajectory(&dir, "a.json", RECORD).unwrap_err();
        assert!(why.contains("is a directory"), "{why}");
        assert!(dir.join("a.json").is_dir());
    }
}

#[cfg(test)]
mod id_tests {
    #[test]
    fn simultaneous_runs_have_distinct_journals_and_evidence_directories() {
        let ids = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..64).map(|_| scope.spawn(|| super::run_id("review"))).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect::<std::collections::BTreeSet<_>>()
        });
        assert_eq!(ids.len(), 64);
    }
}
