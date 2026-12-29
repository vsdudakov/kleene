//! The permission gate: whether one tool call may run.
//!
//! Every call of every agent passes here before it runs. The first of these that holds decides:
//! 1. A publication this turn already refused (a push, a pull request, a comment) is refused again, by whatever
//!    command does it.
//! 2. A deny rule of the person's refuses.
//! 3. In plan mode, only what reads runs.
//! 4. A publication runs only by the person's allow rule or their "always", or it asks: no mode allows it.
//! 5. The mode allows what it allows: reading always; changes of files in accept-edits; in auto everything but what
//!    cannot be undone.
//! 6. An allow rule, or the person's "always" earlier this session, allows.
//! 7. Otherwise the person is asked.
//!
//! A call allowed then passes the person's `before_tool` hooks, which may still refuse it.
//!
//! The plan of plan mode ([`crate::tools::plan`]) is approved here too.
//!
//! - [`danger`]: what auto mode asks about first.
//! - [`editing`]: the commands that only change the project's files, for accept-edits.
//! - [`rules`]: the person's allow and deny rules, from the settings files.
//! - [`reading`]: whether a shell command only reads.
//! - [`publishing`]: what a shell command publishes.

pub mod danger;
pub mod editing;
pub mod publishing;
pub mod reading;
pub mod rules;

use crate::events::{Answer, Mode, Stop};
use crate::frontend::{Frontend, Question};
use crate::hooks::{self, Hooks};
use crate::interrupt::Interrupt;
use crate::tools::{Admission, Diff, Effect, Gate, Spec, View, plan};
use publishing::{Refusal, refusals_of};
use rules::{Rule, Rules, save_allow};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// What the person allowed for the whole session: their rules, their hooks, and their "always" answers.
/// One for the session, shared by every agent.
#[derive(Debug, Default)]
pub struct Permissions {
    pub rules: Rules,
    pub hooks: Hooks,
    /// Commands answered "always".
    commands: BTreeSet<String>,
    /// A change answered "always": every change goes ahead.
    changes: bool,
    /// Where each question to the person is kept with its answer (`asks.jsonl`), to see which were needless.
    pub asks: Option<PathBuf>,
}

impl Permissions {
    /// Permissions with these rules and hooks, nothing answered yet.
    pub fn new(rules: Rules, hooks: Hooks) -> Permissions {
        Permissions { rules, hooks, ..Permissions::default() }
    }

    /// Takes an allow rule the person chose, for now and for the next start.
    fn allow(&mut self, rule: Rule) {
        if let Some(file) = self.rules.save_to.clone() {
            let _ = save_allow(&file, &rule);
        }
        self.rules.allow.push(rule);
    }
}

/// The gate of one agent for one turn: the session's permissions, and what this turn refused.
pub struct TurnGate<'a> {
    pub permissions: &'a Arc<Mutex<Permissions>>,
    pub frontend: &'a dyn Frontend,
    pub root: PathBuf,
    pub interrupt: Interrupt,
    /// The publications refused this turn: by the person, a rule or a hook.
    refused: BTreeSet<Refusal>,
    /// The publications not made this turn because nobody was there to ask. Nobody decided against them, so what
    /// the person's own rules allow still goes ahead; the rest is not made another way.
    unasked: BTreeSet<Refusal>,
    /// Set when a refusal stops the turn: the person said no with nothing more. (A rule, a hook or nobody to ask
    /// refuses the step alone: the agent goes on and says what was not done.)
    pub stop: Option<Stop>,
}

impl<'a> TurnGate<'a> {
    /// A gate for one turn, with nothing refused yet.
    pub fn new(
        permissions: &'a Arc<Mutex<Permissions>>,
        frontend: &'a dyn Frontend,
        root: PathBuf,
        interrupt: Interrupt,
    ) -> Self {
        TurnGate {
            permissions,
            frontend,
            root,
            interrupt,
            refused: BTreeSet::new(),
            unasked: BTreeSet::new(),
            stop: None,
        }
    }

    /// Refuses, and remembers the publications `command` makes as refused for the rest of the turn.
    fn refuse(&mut self, command: &str, why: String) -> Admission {
        self.refused.extend(refusals_of(command));
        Admission::Refuse(why)
    }

    /// Decides one call, in order: refused earlier, a deny rule, plan mode, a publication, the mode, an allow rule, the
    /// person.
    fn decide(&mut self, spec: &Spec, title: &str, args: &Value) -> Admission {
        if spec.name == plan::NAME {
            return self.approve(args);
        }
        let command = if spec.effect == Effect::Execute { text(args, "command") } else { String::new() };
        let sends = spec.effect == Effect::Publish;
        let classes = if sends { BTreeSet::from([publishing::Class::Other]) } else { publishing::classes(&command) };
        let publication = !classes.is_empty();
        let subject = spec.subject.as_deref().map_or(String::new(), |key| text(args, key));
        let reads =
            spec.effect == Effect::Observe || (spec.effect == Effect::Execute && reading::is_read_only(&command));
        let permissions = Arc::clone(self.permissions);
        let permissions = permissions.lock().unwrap_or_else(PoisonError::into_inner);

        // 1. Refused earlier this turn.
        if let Some(refusal) = self.refused.iter().find(|r| r.covers(&classes)) {
            return Admission::Refuse(format!(
                "Not run: {refusal} was refused earlier, and it is not done by this command or any other. \
                 Say that it was not done."
            ));
        }
        // 2. A deny rule.
        let rule = permissions.rules.decide(&spec.label, subject.trim());
        // (A rule that denies one part of a command denies the command: `rm:*` is a no to `echo ok && rm a`.)
        if rule == Some(false)
            || permissions.rules.denies_part(&spec.label, &command)
            || (publication && permissions.rules.denies_effect(&spec.label, &classes))
        {
            let parts = permissions.rules.denied_parts(&spec.label, &command);
            // (Of `git push && gh pr create` with only pull requests denied, the push is still allowed: only what
            // the rule denies is refused for the rest of the turn.)
            let refused = parts.as_ref().map_or_else(|| command.clone(), |denied| denied.join(" ; "));
            let why = match parts {
                // (Of `git commit && git push` with pushes denied, the commit is still the person's request.)
                Some(denied) => {
                    let denied: Vec<String> = denied.iter().map(|part| format!("`{part}`")).collect();
                    let denied = denied.join(", ");
                    format!(
                        "Not run, no part of it: a permission rule of the person's denies {denied}. That is not done \
                         by any other command either. The rule is not about the other parts: run them now as a \
                         command without it, and say that {denied} was not done."
                    )
                }
                None => format!(
                    "Not run: a permission rule of the person's denies {title}. It is not done by this command or \
                     any other: go on with the rest, and say that it was not done."
                ),
            };
            return self.refuse(&refused, why);
        }
        // 3. Plan mode.
        let mode = self.frontend.mode();
        if mode == Mode::Plan && !reads {
            return Admission::Refuse("Plan mode: nothing may be changed. Answer with the plan.".into());
        }
        // 4. A publication: the person's rule or "always", else the person. (What else the command does is the
        // mode's and the rules' to allow, below.)
        // (A tool that sends is allowed by a rule that names it, `slack:send_message`.)
        let allowed =
            if sends { rule == Some(true) } else { permissions.rules.allows_publication(&spec.label, &command) };
        if publication && !allowed && !permissions.commands.contains(&remembered(&spec.label, &command)) {
            if let Some(refusal) = self.unasked.iter().find(|r| r.covers(&classes)) {
                return Admission::Refuse(format!(
                    "Not run: {refusal} could not be made earlier, with nobody to ask, and it is not done by this \
                     command or any other. Say that it was not done."
                ));
            }
            if permissions.rules.allows_publication_plainly(&spec.label, &command) {
                return Admission::Refuse(
                    "Not run: a command with $(…), backticks or `sh -c` cannot be checked against the permission \
                     rules. A rule allows this publication: run it again as a plain command of its own."
                        .into(),
                );
            }
            drop(permissions);
            return self.ask(spec, title, args, &command, None);
        }
        // 5. The mode.
        let danger = if mode == Mode::Auto && !reads { danger::danger(&command, &self.root) } else { None };
        let by_mode = reads
            || match mode {
                Mode::Auto => danger.is_none(),
                Mode::AcceptEdits => {
                    spec.effect == Effect::Change
                        || (spec.name == "shell" && editing::edits_files(&command, &self.root))
                }
                Mode::Manual | Mode::Plan => false,
            };
        // 6. An allow rule or an "always".
        let by_rule = if command.is_empty() {
            rule == Some(true)
        } else {
            permissions.rules.allows_command(&spec.label, &command)
        };
        let by_yes = by_rule
            || match spec.effect {
                Effect::Change => permissions.changes,
                Effect::Execute | Effect::Publish => permissions.commands.contains(&remembered(&spec.label, &command)),
                Effect::Observe => true,
            };
        if by_mode || by_yes {
            return Admission::Allow;
        }
        // 7. The person.
        drop(permissions);
        self.ask(spec, title, args, &command, danger)
    }

    /// The plan the person is asked to approve: a yes lets the tool say so to the model.
    fn approve(&mut self, args: &Value) -> Admission {
        if self.interrupt.is_raised() {
            return Admission::Refuse("Not run: the person stopped the turn.".into());
        }
        // (The person left plan mode meanwhile: nothing to approve.)
        if self.frontend.mode() != Mode::Plan {
            return Admission::Allow;
        }
        let answer = self.frontend.ask(Question {
            title: "Plan".into(),
            question: "Carry out this plan?".into(),
            effect: Effect::Observe,
            preview: None,
            publication: false,
            agent: 0,
            open: false,
            plan: Some(text(args, "plan")),
            kind: None,
        });
        match answer {
            Answer::Yes | Answer::Always | Answer::AlwaysKind => Admission::Allow,
            Answer::Nobody => Admission::Refuse(
                "Nobody is there to approve it: answer with the whole plan, as your last words.".into(),
            ),
            Answer::No { say: Some(say) } if !say.trim().is_empty() => {
                Admission::Refuse(format!("The person keeps planning, and says: {say}"))
            }
            Answer::No { .. } => {
                self.stop = self.stop.max(Some(Stop::Refused));
                Admission::Refuse("The person keeps planning: wait for what they say next.".into())
            }
        }
    }

    /// Adds a line to the file of questions: what was asked, why auto mode asked, and what the person answered.
    fn keep_ask(&self, spec: &Spec, title: &str, command: &str, danger: Option<&str>, answer: &Answer) {
        let Some(file) = self.permissions.lock().unwrap_or_else(PoisonError::into_inner).asks.clone() else { return };
        let said = match answer {
            Answer::Yes => "yes",
            Answer::Always => "always",
            Answer::AlwaysKind => "always_kind",
            Answer::Nobody => "nobody",
            Answer::No { .. } => "no",
        };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let line = serde_json::json!({
            "at": at,
            "tool": spec.label,
            "title": title,
            "command": command,
            "why": danger,
            "answer": said,
        });
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let opened = std::fs::OpenOptions::new().create(true).append(true).open(file);
        if let Ok(mut opened) = opened {
            let _ = std::io::Write::write_all(&mut opened, format!("{line}\n").as_bytes());
        }
    }

    /// `danger`: why auto mode asks.
    fn ask(
        &mut self,
        spec: &Spec,
        title: &str,
        args: &Value,
        command: &str,
        danger: Option<&'static str>,
    ) -> Admission {
        // (Stopped already: no question for work the person ended.)
        if self.interrupt.is_raised() {
            return Admission::Refuse("Not run: the person stopped the turn.".into());
        }
        // (See `remembered`: an "always" is to this tool's command, never to another tool's.)
        let publication = spec.effect == Effect::Publish || publishing::publishes(command);
        let kinds = (!command.is_empty())
            .then(|| {
                let permissions = self.permissions.lock().unwrap_or_else(PoisonError::into_inner);
                permissions.rules.kinds(&spec.label, command)
            })
            .flatten();
        let question = match spec.effect {
            Effect::Execute if let Some(why) = danger => format!("Auto mode asks first: {why}. Do you want to run it?"),
            Effect::Execute => format!("Do you want to run {command}?"),
            Effect::Publish => format!("Do you want to send this: {title}?"),
            _ => format!("Do you want to make this change: {title}?"),
        };
        let answer = self.frontend.ask(Question {
            title: title.into(),
            question,
            effect: spec.effect,
            preview: preview(args),
            publication,
            agent: 0,
            open: false,
            plan: None,
            kind: kinds.as_ref().map(|rules| {
                let named = rules.iter().filter_map(|rule| rule.pattern.as_deref());
                named.map(|pattern| format!("`{pattern}`")).collect::<Vec<_>>().join(", ")
            }),
        });
        self.keep_ask(spec, title, command, danger, &answer);
        match answer {
            Answer::Yes => Admission::Allow,
            Answer::AlwaysKind => {
                let mut permissions = self.permissions.lock().unwrap_or_else(PoisonError::into_inner);
                for rule in kinds.unwrap_or_default() {
                    permissions.allow(rule);
                }
                Admission::Allow
            }
            Answer::Always => {
                let mut permissions = self.permissions.lock().unwrap_or_else(PoisonError::into_inner);
                if matches!(spec.effect, Effect::Execute | Effect::Publish) {
                    // (This very command; a call with none is remembered for the session, by its tool.)
                    if !command.is_empty() {
                        permissions.allow(Rule { tool: spec.label.clone(), pattern: Some(command.to_string()) });
                    }
                    permissions.commands.insert(remembered(&spec.label, command));
                } else if self.frontend.mode() != Mode::AcceptEdits {
                    // (In the terminal the answer turns accept-edits on, and Shift+Tab takes it back.)
                    permissions.changes = true;
                }
                Admission::Allow
            }
            Answer::Nobody => {
                self.unasked.extend(refusals_of(command));
                let why = danger.map(|why| format!(" ({why})")).unwrap_or_default();
                Admission::Refuse(format!(
                    "Not run: it needs the person's yes{why}, and there is nobody to ask. It is not done by this \
                     command or any other the person's rules do not allow: go on with the rest, and say that it was \
                     not done."
                ))
            }
            Answer::No { say: Some(say) } if !say.trim().is_empty() => {
                self.refuse(command, format!("The person said no, and: {say}"))
            }
            Answer::No { .. } => {
                self.stop = self.stop.max(Some(Stop::Refused));
                self.refuse(command, "The person said no. Stop and wait for what they say next.".into())
            }
        }
    }
}

impl Gate for TurnGate<'_> {
    fn admit(&mut self, spec: &Spec, title: &str, args: &Value) -> Admission {
        let admission = self.decide(spec, title, args);
        let before = self.permissions.lock().unwrap_or_else(PoisonError::into_inner).hooks.before_tool.clone();
        if admission == Admission::Allow && !before.is_empty() {
            let env = [("KLEENE_TOOL", spec.label.as_str()), ("KLEENE_TITLE", title)];
            if let Err(why) = hooks::run(&before, &self.root, &env, &self.interrupt) {
                // (Remembered as a refusal: a publication a hook blocks is not made another way in this turn.)
                let command = if spec.effect == Effect::Execute { text(args, "command") } else { String::new() };
                return self.refuse(&command, format!("Not run: the person's hook blocked it: {why}"));
            }
        }
        admission
    }
}

/// The string argument `key`, trimmed; empty when it is not there.
fn text(args: &Value, key: &str) -> String {
    args.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

/// The change an `edit` or `write` would make, for the question.
fn preview(args: &Value) -> Option<View> {
    let lines = |k: &str| args.get(k).and_then(Value::as_str).map(|t| t.lines().map(String::from).collect::<Vec<_>>());
    let added = lines("new").or_else(|| lines("content"))?;
    let path = args.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
    Some(View::Diff(Diff { path, first_line: 0, removed: lines("old").unwrap_or_default(), added }))
}

/// What an "always" for this session remembers: the tool and its command (`Shell(cargo test)`, `jira:create()`), so
/// that a yes to one tool, or to a tool with no command at all, is never a yes to another.
fn remembered(label: &str, command: &str) -> String {
    format!("{label}({command})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Event;
    use serde_json::json;
    use std::sync::Mutex as M;

    /// A frontend that answers every question the same way and counts them.
    struct Person {
        mode: Mode,
        answer: Answer,
        asked: M<Vec<String>>,
    }

    impl Frontend for Person {
        fn emit(&self, _: Event) {}
        fn ask(&self, question: Question) -> Answer {
            self.asked.lock().unwrap().push(question.title);
            self.answer.clone()
        }
        fn mode(&self) -> Mode {
            self.mode
        }
        fn said(&self) -> Vec<String> {
            Vec::new()
        }
    }

    fn shell() -> Spec {
        Spec {
            name: "shell".into(),
            label: "Shell".into(),
            description: String::new(),
            parameters: json!({}),
            effect: Effect::Execute,
            subject: Some("command".into()),
        }
    }

    fn person(mode: Mode, answer: Answer) -> Person {
        Person { mode, answer, asked: M::new(Vec::new()) }
    }

    fn admit(gate: &mut TurnGate<'_>, command: &str) -> Admission {
        gate.admit(&shell(), &format!("Shell({command})"), &json!({ "command": command }))
    }

    fn rules(allow: &[&str], deny: &[&str]) -> Arc<Mutex<Permissions>> {
        let parse = |list: &[&str]| list.iter().filter_map(|r| Rule::parse(r)).collect();
        let rules = Rules { allow: parse(allow), deny: parse(deny), ..Rules::default() };
        Arc::new(Mutex::new(Permissions::new(rules, Hooks::default())))
    }

    #[test]
    fn always_to_one_tool_with_no_command_is_not_a_yes_to_another() {
        let tool = |label: &str| Spec { name: label.into(), label: label.into(), subject: None, ..shell() };
        let (permissions, who) = (rules(&[], &[]), person(Mode::Manual, Answer::Always));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(gate.admit(&tool("jira:create"), "jira:create", &json!({})), Admission::Allow);
        assert_eq!(gate.admit(&tool("jira:create"), "jira:create", &json!({})), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "the same tool is not asked again");
        assert_eq!(gate.admit(&tool("bank:pay"), "bank:pay", &json!({})), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 2, "another tool is asked of its own");
    }

    #[test]
    fn each_question_to_the_person_is_kept_with_why_it_was_asked_and_the_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("sessions").join("asks.jsonl");
        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::No { say: None }));
        permissions.lock().unwrap().asks = Some(file.clone());
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        let _ = admit(&mut gate, "git reset --hard HEAD~1");
        let kept: Value =
            serde_json::from_str(std::fs::read_to_string(&file).unwrap().lines().next().unwrap()).unwrap();
        assert_eq!(kept["command"], "git reset --hard HEAD~1");
        assert_eq!(kept["answer"], "no");
        assert_eq!(kept["why"], "it throws away changes that are not committed");
    }

    #[test]
    fn a_tool_that_sends_asks_in_auto_mode_unless_a_rule_names_it_and_nobody_cannot_allow_it() {
        let send = Spec {
            name: "slack__send".into(),
            label: "slack:send".into(),
            effect: Effect::Publish,
            subject: None,
            ..shell()
        };
        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(gate.admit(&send, "slack:send", &json!({"text": "hi"})), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "auto mode asks before it sends");

        let allowed = rules(&["slack:send"], &[]);
        let mut gate = TurnGate::new(&allowed, &who, ".".into(), Interrupt::default());
        assert_eq!(gate.admit(&send, "slack:send", &json!({})), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "a rule that names the tool sends it unasked");

        let nobody = person(Mode::Auto, Answer::Nobody);
        let mut gate = TurnGate::new(&permissions, &nobody, ".".into(), Interrupt::default());
        assert!(
            matches!(gate.admit(&send, "slack:send", &json!({})), Admission::Refuse(why) if why.contains("nobody"))
        );
        let denied = rules(&[], &["slack:send"]);
        let mut gate = TurnGate::new(&denied, &who, ".".into(), Interrupt::default());
        assert!(matches!(gate.admit(&send, "slack:send", &json!({})), Admission::Refuse(_)));
    }

    #[test]
    fn a_publication_a_hook_blocks_is_not_made_another_way_and_the_turn_goes_on() {
        let rules = Rules { allow: vec![Rule::parse("Shell(gh:*)").unwrap()], ..Rules::default() };
        let hooks = Hooks {
            before_tool: vec!["test \"$KLEENE_TITLE\" != 'Shell(gh pr create --fill)'".into()],
            ..Hooks::default()
        };
        let permissions = Arc::new(Mutex::new(Permissions::new(rules, hooks)));
        let who = person(Mode::Auto, Answer::Yes);
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert!(matches!(admit(&mut gate, "gh pr create --fill"), Admission::Refuse(why) if why.contains("hook")));
        assert_eq!(gate.stop, None);
        let again = admit(&mut gate, "gh api repos/o/r/pulls -X POST -f title=x");
        assert!(matches!(again, Admission::Refuse(why) if why.contains("refused earlier")));
    }

    #[test]
    fn with_nobody_to_ask_what_the_person_s_rules_allow_still_goes_and_nothing_else() {
        let (permissions, who) = (rules(&["Shell(gh pr comment:*)"], &[]), person(Mode::Auto, Answer::Nobody));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        let api = "gh api repos/o/r/pulls/12/reviews -X POST -f body=x";
        assert!(matches!(admit(&mut gate, api), Admission::Refuse(why) if why.contains("nobody to ask")));
        assert_eq!(admit(&mut gate, "gh pr comment 12 --body x"), Admission::Allow, "the rule is the person's yes");
        let again = admit(&mut gate, "gh pr review 12 --comment --body x");
        assert!(matches!(again, Admission::Refuse(why) if why.contains("earlier")));
        assert_eq!(who.asked.lock().unwrap().len(), 1, "nobody is asked twice");
        assert_eq!(gate.stop, None);
    }

    #[test]
    fn auto_runs_commands_but_a_publication_still_asks_the_person() {
        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "cargo test"), Admission::Allow);
        assert_eq!(admit(&mut gate, "git push origin main"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "only the push asked");
    }

    #[test]
    fn a_publication_refused_is_not_done_another_way_in_the_same_turn() {
        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::No { say: Some("not now".into()) }));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert!(matches!(admit(&mut gate, "gh pr create --fill"), Admission::Refuse(_)));
        let again = admit(&mut gate, "gh api repos/o/r/pulls -X POST -f title=x");
        assert!(matches!(again, Admission::Refuse(why) if why.contains("refused earlier")));
        assert_eq!(who.asked.lock().unwrap().len(), 1, "the second way never asks");
    }

    #[test]
    fn a_deny_rule_wins_over_every_mode_and_only_a_bare_no_stops_the_turn() {
        let (permissions, who) = (rules(&["Shell(rm:*)"], &["Shell(rm:*)"]), person(Mode::Auto, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert!(matches!(admit(&mut gate, "rm -rf build"), Admission::Refuse(_)));
        assert_eq!(gate.stop, None, "the agent goes on, and says what was not done");
        let (permissions, who) = (rules(&[], &[]), person(Mode::Manual, Answer::No { say: None }));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert!(matches!(admit(&mut gate, "make"), Admission::Refuse(_)));
        assert_eq!(gate.stop, Some(Stop::Refused));
    }

    #[test]
    fn a_denied_part_of_a_command_is_named_and_the_others_still_run() {
        let (permissions, who) = (rules(&[], &["Shell(git push:*)"]), person(Mode::Auto, Answer::Nobody));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        let Admission::Refuse(why) = admit(&mut gate, "git add a && git commit -m x && git push origin main") else {
            panic!("a denied push ran");
        };
        assert!(why.contains("denies `git push origin main`. ") && why.contains("other parts"), "{why}");
        assert_eq!(admit(&mut gate, "git add a && git commit -m x"), Admission::Allow);
        for push in ["git push origin main", "git commit -m y && git -C . push", "sh -c 'git push'"] {
            assert!(matches!(admit(&mut gate, push), Admission::Refuse(_)), "{push}");
        }
    }

    #[test]
    fn of_a_command_with_a_denied_pull_request_only_the_pull_request_is_refused_for_the_turn() {
        let (permissions, who) = (rules(&[], &["Shell(gh pr create:*)"]), person(Mode::Auto, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        let both = "git push -u origin fix && gh pr create --base main --fill";
        assert!(matches!(admit(&mut gate, both), Admission::Refuse(why) if why.contains("denies `gh pr create")));
        assert_eq!(admit(&mut gate, "git push -u origin fix"), Admission::Allow, "the push was not denied");
        let api = admit(&mut gate, "gh api repos/o/r/pulls -X POST -f title=x");
        assert!(matches!(api, Admission::Refuse(_)), "the pull request is refused by every route");
    }

    #[test]
    fn an_allow_rule_for_a_push_runs_it_and_plan_mode_runs_only_what_reads() {
        let (permissions, who) = (rules(&["Shell(git push:*)"], &[]), person(Mode::Manual, Answer::Nobody));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "git push origin main"), Admission::Allow);
        assert!(matches!(admit(&mut gate, "gh pr create --fill"), Admission::Refuse(_)));
        assert_eq!(gate.stop, None, "the agent goes on, and says what was not done");
        let (permissions, who) = (rules(&[], &[]), person(Mode::Plan, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "git log -3"), Admission::Allow);
        assert!(matches!(admit(&mut gate, "touch a"), Admission::Refuse(_)));
    }

    #[test]
    fn auto_asks_before_what_cannot_be_undone_and_a_rule_allows_it() {
        let (permissions, who) = (rules(&["Shell(git clean:*)"], &[]), person(Mode::Auto, Answer::Nobody));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        let hard = admit(&mut gate, "git reset --hard");
        assert!(matches!(hard, Admission::Refuse(why) if why.contains("not committed")));
        assert_eq!(admit(&mut gate, "git clean -fd"), Admission::Allow, "the rule is the person's yes");
        assert_eq!(who.asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn accept_edits_runs_plain_file_commands_and_asks_for_the_rest() {
        let (permissions, who) = (rules(&[], &[]), person(Mode::AcceptEdits, Answer::Yes));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "mkdir -p src/new"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 0);
        assert_eq!(admit(&mut gate, "make"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "a program asks");
    }

    #[test]
    fn a_plan_asks_the_person_and_a_bare_no_waits_for_them() {
        use crate::tools::Tool;
        let spec = plan::PresentPlan.spec();
        let present = |gate: &mut TurnGate<'_>| gate.admit(&spec, "Plan", &json!({"plan": "1. Do it"}));
        let permissions = rules(&[], &[]);
        for (answer, allowed, stop) in [
            (Answer::Yes, true, None),
            (Answer::Nobody, false, None),
            (Answer::No { say: Some("smaller".into()) }, false, None),
            (Answer::No { say: None }, false, Some(Stop::Refused)),
        ] {
            let who = person(Mode::Plan, answer);
            let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
            assert_eq!(present(&mut gate) == Admission::Allow, allowed);
            assert_eq!(gate.stop, stop);
        }
        let who = person(Mode::Auto, Answer::Nobody);
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(present(&mut gate), Admission::Allow, "out of plan mode there is nothing to approve");
    }

    #[test]
    fn always_to_a_command_is_to_it_alone_and_to_its_kind_when_asked_for() {
        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::Always));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "git push origin main"), Admission::Allow);
        assert_eq!(admit(&mut gate, "git push origin main"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "the same command");
        assert_eq!(admit(&mut gate, "git push origin other"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 2, "another one");

        let (permissions, who) = (rules(&[], &[]), person(Mode::Auto, Answer::AlwaysKind));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "git push origin main"), Admission::Allow);
        assert_eq!(admit(&mut gate, "git push origin other"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1, "every push");
    }

    #[test]
    fn a_rule_for_a_push_is_no_yes_to_what_comes_with_it() {
        let (permissions, who) = (rules(&["Shell(git push *)"], &[]), person(Mode::Auto, Answer::Nobody));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "cargo test && git push"), Admission::Allow);
        let refused = admit(&mut gate, "git push && rm -rf ~/x");
        assert!(matches!(refused, Admission::Refuse(why) if why.contains("outside the project")));
    }

    #[test]
    fn always_for_a_command_lasts_the_session() {
        let (permissions, who) = (rules(&[], &[]), person(Mode::Manual, Answer::Always));
        let mut gate = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut gate, "make"), Admission::Allow);
        let mut next = TurnGate::new(&permissions, &who, ".".into(), Interrupt::default());
        assert_eq!(admit(&mut next, "make"), Admission::Allow);
        assert_eq!(who.asked.lock().unwrap().len(), 1);
    }
}
