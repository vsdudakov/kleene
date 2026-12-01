//! The engine's link to its caller: events out, answers and the mode in,
//! and the gate that decides each tool call by the mode and the answers.

use crate::config::Mode;
use crate::events::{Answer, Event};
use crate::interrupt::Interrupt;
use crate::rules::{Rule, Rules, save_allow};
use crate::tools::{Admission, Diff, Effect, Gate, ToolSpec, ToolView, read_only};
use serde_json::Value;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// What the engine needs from whoever runs it.
pub trait Io {
    fn emit(&mut self, event: Event);
    /// Waits for the answer to the question emitted with `id`.
    fn answer(&mut self, id: u64) -> Answer;
    /// The mode now; the person may change it while a run works.
    fn mode(&mut self) -> Mode;
}

/// The right to change files, taken at the first change a run makes (so a
/// run that only reads, or hands its work to units, never holds it).
pub trait WriteAccess {
    /// Holds the write lease from now to the run's end; `false` when the
    /// run was cancelled while waiting for it.
    fn ensure(&mut self, io: &mut dyn Io, interrupt: &Interrupt) -> bool;
}

/// Yeses that last the session, and the saved rules.
#[derive(Clone, Debug, Default)]
pub struct Permissions {
    pub commands: BTreeSet<String>,
    pub edits: bool,
    pub rules: Rules,
    pub hooks: crate::hooks::Hooks,
}

/// One call's gate: the mode, the lasting yeses, else the person.
pub(super) struct Asker<'a> {
    pub io: &'a mut dyn Io,
    pub permissions: &'a mut Permissions,
    pub next_id: &'a mut u64,
    /// Time spent waiting for the person, left out of the run's time.
    pub waited: &'a mut Duration,
    /// The step only reads: no edit, no command that may change something.
    pub read_only: bool,
    /// A unit's files: changes anywhere else are refused.
    pub scope: Option<&'a [String]>,
    pub access: &'a mut dyn WriteAccess,
    pub interrupt: &'a Interrupt,
    pub root: &'a std::path::Path,
    pub log: &'a mut dyn FnMut(&Event),
}

impl Asker<'_> {
    fn emit(&mut self, event: Event) {
        (self.log)(&event);
        self.io.emit(event);
    }
}

impl Gate for Asker<'_> {
    fn admit(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Admission {
        let mut admission = self.decide(spec, title, args);
        if admission == Admission::Allow && !self.permissions.hooks.before_tool.is_empty() {
            let env = [("KLEENE_TOOL", spec.label.as_str()), ("KLEENE_TITLE", title)];
            if let Err(why) = crate::hooks::run(&self.permissions.hooks.before_tool, self.root, &env, self.interrupt) {
                admission = Admission::Refuse(format!("Blocked by a hook: {why}"));
            }
        }
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim();
        let writes =
            spec.effect == Effect::Change || (spec.effect == Effect::Execute && !read_only::is_read_only(command));
        if admission == Admission::Allow && writes && !self.access.ensure(&mut *self.io, self.interrupt) {
            return Admission::Refuse("Cancelled while waiting for the write lease.".into());
        }
        admission
    }
}

impl Asker<'_> {
    fn decide(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Admission {
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let subject = spec.subject.as_deref().and_then(|k| args.get(k)).and_then(Value::as_str).unwrap_or_default();
        match self.permissions.rules.decide(&spec.label, subject.trim()) {
            Some(false) => return Admission::Refuse(format!("Denied by a permission rule: {title}.")),
            Some(true) if !self.read_only || spec.effect == Effect::Observe => return Admission::Allow,
            _ => {}
        }
        if let Some(files) = self.scope
            && spec.effect == Effect::Change
        {
            let path = args.get("path").and_then(Value::as_str).unwrap_or_default().trim_start_matches("./");
            if !files.iter().any(|f| f == path) {
                return Admission::Refuse(format!("This unit may only change {}.", files.join(", ")));
            }
        }
        if self.read_only {
            let reads =
                spec.effect == Effect::Observe || (spec.effect == Effect::Execute && read_only::is_read_only(&command));
            return if reads {
                Admission::Allow
            } else {
                Admission::Refuse("This step only reads: no edits, and only read-only commands.".into())
            };
        }
        let allowed = match (self.io.mode(), spec.effect) {
            (_, Effect::Observe) | (Mode::Auto, _) | (Mode::AcceptEdits, Effect::Change) => true,
            (Mode::Plan, Effect::Change) => {
                return Admission::Refuse("Plan mode: nothing may be changed. Answer with the plan.".into());
            }
            (_, Effect::Change) => self.permissions.edits,
            (_, Effect::Execute) => read_only::is_read_only(&command) || self.permissions.commands.contains(&command),
        };
        if allowed {
            return Admission::Allow;
        }
        *self.next_id += 1;
        let id = *self.next_id;
        let question = match spec.effect {
            Effect::Execute => format!("Do you want to run {command}?"),
            _ => format!("Do you want to make this change: {title}?"),
        };
        self.emit(Event::PermissionAsked {
            id,
            title: title.into(),
            question,
            effect: spec.effect,
            preview: preview(args),
        });
        let asked = Instant::now();
        let answer = self.io.answer(id);
        *self.waited += asked.elapsed();
        match answer {
            Answer::Yes | Answer::Text { .. } => Admission::Allow,
            Answer::Always => {
                if spec.effect == Effect::Execute {
                    let rule = Rule { tool: spec.label.clone(), pattern: Some(command.clone()) };
                    if let Some(file) = self.permissions.rules.save_to.clone() {
                        let _ = save_allow(&file, &rule);
                    }
                    self.permissions.rules.allow.push(rule);
                    self.permissions.commands.insert(command);
                } else {
                    self.permissions.edits = true;
                }
                Admission::Allow
            }
            Answer::Results { .. } => Admission::Refuse("The person did not answer.".into()),
            Answer::No { say } => Admission::Refuse(match say.filter(|s| !s.trim().is_empty()) {
                Some(say) => format!("The person said no, and: {say}"),
                None => "The person said no. Stop and wait for what they say next.".into(),
            }),
        }
    }
}

/// The change an `edit` or `write` would make, for the question.
fn preview(args: &Value) -> Option<ToolView> {
    let text = |k: &str| args.get(k).and_then(Value::as_str).map(|t| t.lines().map(String::from).collect::<Vec<_>>());
    let path = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
    let added = text("new").or_else(|| text("content"))?;
    Some(ToolView::Diff(Diff { path, first_line: 0, removed: text("old").unwrap_or_default(), added }))
}
