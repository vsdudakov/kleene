//! The engine's link to its caller: events out, answers and the mode in,
//! and the gate that decides each tool call by the mode and the answers.

use crate::authority::{AuthorityPolicy, Decision, Operation};
use crate::config::Mode;
use crate::events::StopKind::{Cancelled, NoOneToAsk, Refused, RuleDenied};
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
    /// The messages the person typed for the run in progress since it last asked ([`Command::Add`]).
    ///
    /// [`Command::Add`]: crate::events::Command::Add
    fn added(&mut self) -> Vec<Added> {
        Vec::new()
    }
    /// Messages the run took and no model read before it ended: they are requests of their own, next.
    fn unheard(&mut self, _texts: Vec<String>) {}
    /// Runs one of kleene's workflows for the model, as a tool (`workflow`): its account, or why it could
    /// not run; none where no workflow can be run from here.
    fn helper(&mut self, _flow: &str, _task: &str, _publish: bool) -> Option<Result<String, String>> {
        None
    }
}

/// A message typed while a run works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub text: String,
    /// It asks for the run's result to be posted (as the chooser reads it).
    pub publish: bool,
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
    pub authority: crate::authority::SessionAuthority,
    pub edits: bool,
    pub rules: Rules,
    pub hooks: crate::hooks::Hooks,
    /// The strongest refusal of the current request that was the person's, their rules', or nobody's to
    /// give: what a stop of the request is, rather than kleene's own failure (ADR 0010).
    pub refused: Option<crate::events::StopKind>,
    /// The publications refused in the current request, by effect (ADR 0012, stage 3).
    pub refusals: crate::effects::Refusals,
}

impl Permissions {
    fn refuse(&mut self, kind: crate::events::StopKind, why: String) -> Admission {
        self.refused = self.refused.max(Some(kind));
        Admission::Refuse(why)
    }

    /// Refuses `command`, and when it publishes, what it publishes for the rest of the request, by any command.
    fn refuse_publishing(&mut self, kind: crate::events::StopKind, why: String, command: &str) -> Admission {
        self.refusals.add(command);
        self.refuse(kind, why)
    }
}

/// The gate for a command kleene runs itself rather than the model (the pull request step's push, pull request
/// and comment): the model's shell's, whole — the request's refusals and the deny rules first, then the mode, an
/// allow rule or a lasting yes, else the person. A gate of its own let a pull request a deny rule refused be
/// opened by kleene after the agent was done.
pub(crate) fn admit_command(
    io: &mut dyn Io,
    permissions: &mut Permissions,
    root: &std::path::Path,
    next_id: &mut u64,
    title: &str,
    command: &str,
) -> Admission {
    /// (The session's own step, after the run: no lease to wait for.)
    struct Own;
    impl WriteAccess for Own {
        fn ensure(&mut self, _: &mut dyn Io, _: &Interrupt) -> bool {
            true
        }
    }
    let shell = ToolSpec {
        name: "shell".into(),
        label: "Shell".into(),
        description: String::new(),
        parameters: Value::Null,
        effect: Effect::Execute,
        subject: Some("command".into()),
    };
    let (mut waited, interrupt) = (Duration::ZERO, Interrupt::default());
    let mut log = |_: &Event| {};
    let mut asker = Asker {
        io,
        permissions,
        next_id,
        waited: &mut waited,
        read_only: false,
        scope: None,
        access: &mut Own,
        interrupt: &interrupt,
        root,
        log: &mut log,
    };
    asker.admit(&shell, &format!("{title}({command})"), &serde_json::json!({ "command": command }))
}

/// One call's gate: the mode, the lasting yeses, else the person.
pub(crate) struct Asker<'a> {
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
                admission = self.permissions.refuse(RuleDenied, format!("Blocked by a hook: {why}"));
            }
        }
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim();
        let writes =
            spec.effect == Effect::Change || (spec.effect == Effect::Execute && !read_only::is_read_only(command));
        if admission == Admission::Allow && writes && !self.access.ensure(&mut *self.io, self.interrupt) {
            return self.permissions.refuse(Cancelled, "Cancelled while waiting for the write lease.".into());
        }
        admission
    }
}

impl Asker<'_> {
    /// One precedence, first match wins: (1) restrictions — a read-only
    /// step, plan mode, a unit's files — refuse whatever else says yes;
    /// (2) a deny rule refuses; (3) what the mode lets through (reading,
    /// auto, accept-edits for changes, a read-only command); (4) an allow
    /// rule or a lasting yes; (5) the person is asked. An allow rule only
    /// removes a question; it never lifts a restriction. Protected files and
    /// the sandbox are held by the tools themselves, after this.
    pub(super) fn decide(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Admission {
        // (A publication already on the remote is not done again, by whatever command: ADR 0010.)
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim();
        if spec.effect == Effect::Execute
            && crate::authority::publication_command(command)
            && let Some(done) = crate::publication::already_done(self.root, command)
        {
            return Admission::Refuse(format!(
                "Not done again: {done}. It is already published; say so, and do not repeat it in other words."
            ));
        }
        // (A refusal is of what a command does: a pull request refused is not opened through `gh api`, `curl` or
        // a script either, and a deny rule for one way to publish denies the others. ADR 0012, stage 3.)
        let classes = if spec.effect == Effect::Execute {
            crate::effects::classes(command)
        } else {
            std::collections::BTreeSet::new()
        };
        if !classes.is_empty() {
            if let Some(refusal) = self.permissions.refusals.covering(&classes) {
                return Admission::Refuse(format!(
                    "Not run: {refusal} was refused earlier in this request, and it is not done by this command or \
                     any other. Say that it was not done."
                ));
            }
            if self.permissions.rules.denies_effect(&spec.label, &classes) {
                return self.permissions.refuse_publishing(
                    RuleDenied,
                    format!("Denied by a permission rule for this kind of publication: {title}."),
                    command,
                );
            }
        }
        if let Some(settled) = self.settled(spec, title, args) {
            return settled;
        }
        self.ask(spec, title, args)
    }

    /// Whether the call goes ahead with no question: allowed by the mode, a
    /// rule or a lasting yes, and lifted by no restriction. Sampled edits are
    /// tried only when this holds for every one of them.
    pub(super) fn admits_silently(&mut self, spec: &ToolSpec, args: &Value) -> bool {
        self.settled(spec, "", args) == Some(Admission::Allow)
    }

    /// Steps 1–4 of the precedence; `None`: the person must be asked.
    fn settled(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Option<Admission> {
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let subject = spec.subject.as_deref().and_then(|k| args.get(k)).and_then(Value::as_str).unwrap_or_default();
        let reads =
            spec.effect == Effect::Observe || (spec.effect == Effect::Execute && read_only::is_read_only(&command));
        if !reads {
            // An experiment runs in a private copy: it changes nothing a read-only step guards.
            if self.read_only && spec.name != "experiment" {
                let why = if command.is_empty() { None } else { read_only::obstacle(&command) };
                return Some(Admission::Refuse(match why {
                    Some(why) => format!(
                        "This step only reads: no edits, and only read-only commands; {why}. Print to the output instead of a file, or use `matches` or `literals`."
                    ),
                    None => "This step only reads: no edits, and only read-only commands.".into(),
                }));
            }
            if self.io.mode() == Mode::Plan {
                return Some(self.permissions.refuse(
                    RuleDenied,
                    "Plan mode: nothing may be changed and only read-only commands run. Answer with the plan.".into(),
                ));
            }
        }
        if self.scope.is_some() && spec.effect == Effect::Execute && !reads {
            return Some(Admission::Refuse(
                "Isolated units use file tools; mutating shell commands cannot enforce their file scope.".into(),
            ));
        }
        if let Some(files) = self.scope
            && spec.effect == Effect::Change
        {
            let path = args.get("path").and_then(Value::as_str).unwrap_or_default().trim_start_matches("./");
            if !files.iter().any(|f| f == path) {
                return Some(Admission::Refuse(format!("This unit may only change {}.", files.join(", "))));
            }
        }
        let rule = self.permissions.rules.decide(&spec.label, subject.trim());
        if rule == Some(false) {
            let why = format!("Denied by a permission rule: {title}.");
            return Some(self.permissions.refuse_publishing(RuleDenied, why, &command));
        }
        let operation = match spec.effect {
            Effect::Change => Operation::File(args.get("path").and_then(Value::as_str).unwrap_or_default()),
            Effect::Execute => Operation::Command(&command),
            Effect::Observe => Operation::File(""),
        };
        match self.permissions.authority.decide(operation) {
            Decision::Forbidden(why) => return Some(self.permissions.refuse(RuleDenied, why.into())),
            Decision::NeedsPublication
                if !self.permissions.rules.allows_publication(&spec.label, &command)
                    && !self.permissions.commands.contains(&command) =>
            {
                // (A rule allows it, written plainly: "Do not try another way" left a merge unpushed for a
                // `$(git rev-parse …)` after its push.)
                if self.permissions.rules.allows_publication_plainly(&spec.label, &command) {
                    return Some(Admission::Refuse(
                        "Not run: a command with $(…), backticks or `sh -c` cannot be checked against the permission rules. A rule allows this push or post: run it again as a plain command of its own.".into(),
                    ));
                }
                // (As Claude Code does: whatever the mode, the person is asked. A run with nobody to ask
                // refuses it: see `agents::headless_answer`.)
                return None;
            }
            _ => (),
        }
        let by_mode =
            reads || matches!((self.io.mode(), spec.effect), (Mode::Auto, _) | (Mode::AcceptEdits, Effect::Change));
        let by_yes = rule == Some(true)
            || match spec.effect {
                Effect::Change => self.permissions.edits,
                Effect::Execute => self.permissions.commands.contains(&command),
                Effect::Observe => true,
            };
        (by_mode || by_yes).then_some(Admission::Allow)
    }

    fn ask(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Admission {
        let command = args.get("command").and_then(Value::as_str).unwrap_or_default().trim().to_string();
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
            publication: crate::authority::publication_command(&command),
        });
        let asked = Instant::now();
        let answer = self.io.answer(id);
        *self.waited += asked.elapsed();
        match answer {
            Answer::Text { .. } if crate::authority::publication_command(&command) => {
                self.permissions.refuse_publishing(
                    Refused,
                    "Publication requires an explicit affirmative permission answer".into(),
                    &command,
                )
            }
            Answer::Yes | Answer::Text { .. } => Admission::Allow,
            Answer::Always => {
                if spec.effect == Effect::Execute {
                    // ("Always" to a post or a push is to the kind of it (`gh pr comment:*`), not to this
                    // one command, whose body file and number are never the same again.)
                    let pattern = if crate::authority::publication_command(&command) {
                        let words: Vec<&str> = command.split_whitespace().take(3).collect();
                        format!("{}:*", words.join(" "))
                    } else {
                        command.clone()
                    };
                    let rule = Rule { tool: spec.label.clone(), pattern: Some(pattern) };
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
            Answer::Results { .. } => self.permissions.refuse(NoOneToAsk, "The person did not answer.".into()),
            // (No person refused: the run's mode did, and its words are for the model as they are.)
            Answer::No { say: Some(say) }
                if say == crate::agents::NOBODY_TO_ASK || say == crate::agents::NOBODY_TO_PUBLISH =>
            {
                self.permissions.refuse(NoOneToAsk, say)
            }
            Answer::No { say } => self.permissions.refuse_publishing(
                Refused,
                match say.filter(|s| !s.trim().is_empty()) {
                    Some(say) => format!("The person said no, and: {say}"),
                    None => "The person said no. Stop and wait for what they say next.".into(),
                },
                &command,
            ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct FakeIo {
        mode: Mode,
        asked: usize,
    }

    impl Io for FakeIo {
        fn emit(&mut self, event: Event) {
            if matches!(event, Event::PermissionAsked { .. }) {
                self.asked += 1;
            }
        }
        fn answer(&mut self, _: u64) -> Answer {
            Answer::No { say: None }
        }
        fn mode(&mut self) -> Mode {
            self.mode
        }
    }

    struct Free;

    impl WriteAccess for Free {
        fn ensure(&mut self, _: &mut dyn Io, _: &Interrupt) -> bool {
            true
        }
    }

    fn spec(label: &str, effect: Effect, subject: &str) -> ToolSpec {
        ToolSpec {
            name: label.to_lowercase(),
            label: label.into(),
            description: String::new(),
            parameters: json!({}),
            effect,
            subject: Some(subject.into()),
        }
    }

    /// The gate's answer for one call, with these allow rules.
    fn admit(
        mode: Mode,
        allow: &[(&str, Option<&str>)],
        scope: Option<&[String]>,
        read_only: bool,
        spec: &ToolSpec,
        args: &Value,
    ) -> (Admission, usize) {
        let mut io = FakeIo { mode, asked: 0 };
        let rules = Rules {
            allow: allow.iter().map(|(t, p)| Rule { tool: (*t).into(), pattern: p.map(String::from) }).collect(),
            ..Rules::default()
        };
        let mut permissions = Permissions { rules, ..Permissions::default() };
        let (mut next_id, mut waited, mut access, interrupt) = (0, Duration::ZERO, Free, Interrupt::default());
        let mut log = |_: &Event| {};
        let mut asker = Asker {
            io: &mut io,
            permissions: &mut permissions,
            next_id: &mut next_id,
            waited: &mut waited,
            read_only,
            scope,
            access: &mut access,
            interrupt: &interrupt,
            root: &std::env::temp_dir(),
            log: &mut log,
        };
        let admission = asker.admit(spec, "t", args);
        (admission, io.asked)
    }

    #[test]
    fn an_allow_rule_never_lifts_plan_mode_a_unit_s_scope_or_a_read_only_step() {
        let edit = spec("Edit", Effect::Change, "path");
        let shell = spec("Shell", Effect::Execute, "command");
        let a = json!({"path": "src/a.rs"});
        let allow_edit = [("Edit", None)];
        assert!(matches!(admit(Mode::Plan, &allow_edit, None, false, &edit, &a).0, Admission::Refuse(_)));
        let mine = vec!["src/b.rs".to_string()];
        assert!(matches!(admit(Mode::Auto, &allow_edit, Some(&mine), false, &edit, &a).0, Admission::Refuse(_)));
        assert!(matches!(admit(Mode::Ask, &allow_edit, None, true, &edit, &a).0, Admission::Refuse(_)));
        let touch = json!({"command": "touch x"});
        let allow_shell = [("Shell", None)];
        assert!(matches!(admit(Mode::Plan, &allow_shell, None, false, &shell, &touch).0, Admission::Refuse(_)));
        assert!(matches!(admit(Mode::Ask, &allow_shell, None, true, &shell, &touch).0, Admission::Refuse(_)));
        // Where nothing restricts it, the rule removes the question.
        assert_eq!(admit(Mode::Ask, &allow_edit, None, false, &edit, &a), (Admission::Allow, 0));
        assert_eq!(admit(Mode::Ask, &allow_shell, None, false, &shell, &touch), (Admission::Allow, 0));
        assert_eq!(admit(Mode::Ask, &[], None, false, &shell, &touch).1, 1, "no rule: it asks");
        // Reading is never restricted.
        let read = spec("Read", Effect::Observe, "path");
        assert_eq!(admit(Mode::Plan, &[], Some(&mine), true, &read, &a), (Admission::Allow, 0));
    }
    /// The gate's answer to a command, against these permissions as earlier calls left them; and whether the
    /// person was asked (the fake person says no).
    fn command(permissions: &mut Permissions, command: &str) -> (bool, usize) {
        let mut io = FakeIo { mode: Mode::Auto, asked: 0 };
        let (mut next_id, mut waited, mut access, interrupt) = (0, Duration::ZERO, Free, Interrupt::default());
        let mut log = |_: &Event| {};
        let mut asker = Asker {
            io: &mut io,
            permissions,
            next_id: &mut next_id,
            waited: &mut waited,
            read_only: false,
            scope: None,
            access: &mut access,
            interrupt: &interrupt,
            root: &std::env::temp_dir(),
            log: &mut log,
        };
        let shell = spec("Shell", Effect::Execute, "command");
        let admitted = asker.admit(&shell, "t", &json!({ "command": command })) == Admission::Allow;
        (admitted, io.asked)
    }

    fn with_rules(allow: &[&str], deny: &[&str]) -> Permissions {
        let rule = |p: &&str| Rule { tool: "Shell".into(), pattern: Some((*p).into()) };
        let rules = Rules {
            allow: allow.iter().map(rule).collect(),
            deny: deny.iter().map(rule).collect(),
            ..Rules::default()
        };
        Permissions { rules, ..Permissions::default() }
    }

    #[test]
    fn a_pull_request_the_person_refused_is_not_opened_by_another_command_and_a_push_allowed_apart_goes_ahead() {
        let mut p = with_rules(&["gh api -X POST:*", "git push:*"], &[]);
        assert_eq!(command(&mut p, "gh pr create --fill"), (false, 1), "asked, and the person says no");
        let api = "gh api -X POST repos/acme/api/pulls -f head=fix -f base=main";
        assert_eq!(
            command(&mut p, api),
            (false, 0),
            "a rule allows `gh api -X POST`, but the pull request was refused"
        );
        assert_eq!(command(&mut p, "sh -c 'gh pr create --fill'"), (false, 0));
        assert_eq!(command(&mut p, "curl -X POST https://api.github.com/repos/acme/api/pulls -d '{}'"), (false, 0));
        assert_eq!(command(&mut p, "git push origin fix"), (true, 0), "a push is another effect");
        // (A session working for the same request — a worktree, a helper — holds the same refusals.)
        let mut helper = p.clone();
        assert_eq!(command(&mut helper, api), (false, 0));
        // A new request begins with none.
        p.refusals.clear();
        assert_eq!(command(&mut p, api), (true, 0));
    }

    #[test]
    fn a_publication_kleene_makes_itself_is_held_by_the_deny_rules_and_the_requests_refusals() {
        // (The pull request step after the agent: a deny rule of `gh pr create` let kleene open it all the same.)
        let mut permissions = with_rules(&["git push:*"], &["gh pr create:*"]);
        let (mut io, mut id) = (FakeIo { mode: Mode::Auto, asked: 0 }, 0);
        let root = std::env::temp_dir();
        let mut admit = |p: &mut Permissions, command: &str| {
            super::admit_command(&mut io, p, &root, &mut id, "Pull request", command) == Admission::Allow
        };
        assert!(!admit(&mut permissions, "gh pr create --head fix/typo --title 'Fix' --body-file /tmp/b.md"));
        assert!(admit(&mut permissions, "git push -u origin fix/typo"), "the push allowed apart goes ahead");
        // (A pull request refused in the request is not opened by kleene's step either, by rule or not.)
        let mut permissions = Permissions::default();
        permissions.refusals.add("gh pr create --fill");
        assert!(!admit(&mut permissions, "gh pr create --head b --title t --body-file f"));
        drop(admit);
        assert_eq!(io.asked, 0, "refused before anyone is asked");
    }

    #[test]
    fn a_deny_rule_for_one_way_to_publish_denies_the_others_and_not_another_effect() {
        let mut p = with_rules(&["gh api -X POST:*", "git push:*"], &["gh pr create:*"]);
        let api = "gh api -X POST repos/acme/api/pulls -f head=fix -f base=main";
        assert_eq!(command(&mut p, api), (false, 0));
        assert_eq!(p.refused, Some(crate::events::StopKind::RuleDenied));
        assert_eq!(command(&mut p, "git push origin fix"), (true, 0));
        assert_eq!(command(&mut p, "gh api repos/acme/api/pulls/7/comments"), (true, 0), "reading is no publication");
    }

    #[test]
    fn a_refused_publication_whose_effect_cannot_be_told_refuses_every_publication() {
        let mut p = with_rules(&[], &[]);
        assert_eq!(command(&mut p, "git push origin $(git branch --show-current)"), (false, 1));
        p.rules = with_rules(&["git push:*", "gh pr comment:*"], &[]).rules;
        assert_eq!(command(&mut p, "git push origin main"), (false, 0));
        assert_eq!(command(&mut p, "gh pr comment 7 --body hi"), (false, 0));
        assert_eq!(command(&mut p, "git status"), (true, 0));
    }

    #[test]
    fn auto_and_a_general_shell_rule_do_not_grant_publication_the_person_is_asked() {
        let shell = spec("Shell", Effect::Execute, "command");
        let args = json!({"command":"git push origin main"});
        for allow in [vec![], vec![("Shell", None)]] {
            let (answer, asked) = admit(Mode::Auto, &allow, None, false, &shell, &args);
            assert!(matches!(answer, Admission::Refuse(_)), "the fake person says no");
            assert_eq!(asked, 1, "auto mode asks: it does not post on its own");
        }
        assert_eq!(
            admit(Mode::Auto, &[("Shell", Some("git push:*"))], None, false, &shell, &args),
            (Admission::Allow, 0)
        );
        assert_eq!(admit(Mode::Ask, &[], None, false, &shell, &args).1, 1);
    }
    #[test]
    fn always_to_a_post_allows_its_kind_and_nobody_s_run_never_posts() {
        struct Always;
        impl Io for Always {
            fn emit(&mut self, _: Event) {}
            fn answer(&mut self, _: u64) -> Answer {
                Answer::Always
            }
            fn mode(&mut self) -> Mode {
                Mode::Auto
            }
        }
        let shell = spec("Shell", Effect::Execute, "command");
        let mut permissions = Permissions::default();
        let (mut next_id, mut waited, mut access, interrupt) = (0, Duration::ZERO, Free, Interrupt::default());
        let mut log = |_: &Event| {};
        let mut asker = Asker {
            io: &mut Always,
            permissions: &mut permissions,
            next_id: &mut next_id,
            waited: &mut waited,
            read_only: false,
            scope: None,
            access: &mut access,
            interrupt: &interrupt,
            root: &std::env::temp_dir(),
            log: &mut log,
        };
        let post = json!({"command": "gh pr comment 7 --repo acme/api --body-file /tmp/a.md"});
        assert_eq!(asker.decide(&shell, "Comment", &post), Admission::Allow);
        let next = json!({"command": "gh pr comment 8 --repo acme/web --body-file /tmp/b.md"});
        assert_eq!(asker.decide(&shell, "Comment", &next), Admission::Allow);
        assert_eq!(next_id, 1, "the second post is allowed by the rule the first answer saved");
        let asked = |publication| Event::PermissionAsked {
            id: 1,
            title: String::new(),
            question: String::new(),
            effect: Effect::Execute,
            preview: None,
            publication,
        };
        assert_eq!(crate::agents::headless_answer(Mode::Auto, &asked(false)), Answer::Yes);
        assert!(matches!(crate::agents::headless_answer(Mode::Auto, &asked(true)), Answer::No { .. }));
    }

    #[test]
    fn even_an_explicit_edit_allow_cannot_change_host_control_state() {
        let edit = spec("Edit", Effect::Change, "path");
        for path in [".git/config", ".kleene/settings.json", ".kleene/commits/task.json"] {
            assert!(matches!(
                admit(Mode::Auto, &[("Edit", None)], None, false, &edit, &json!({"path":path})).0,
                Admission::Refuse(_)
            ));
        }
    }
}
