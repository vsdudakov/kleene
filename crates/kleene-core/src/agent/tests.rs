use super::*;
use crate::budget::Budget;
use crate::events::Answer;
use crate::frontend::Question;
use crate::model::ToolCall;
use crate::tools::files::{Read, Write};
use crate::tools::shell::Shell;
use std::sync::Mutex as M;

/// A model that gives these replies in order.
struct Script(M<Vec<Reply>>);

impl Model for Script {
    fn name(&self) -> &'static str {
        "script"
    }
    fn complete(&self, _: &Request<'_>, _: &crate::Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let mut replies = self.0.lock().unwrap();
        Ok(if replies.is_empty() { words("(nothing more)") } else { replies.remove(0) })
    }
}

fn words(text: &str) -> Reply {
    Reply { content: text.into(), ..Reply::default() }
}

fn calls(calls: &[(&str, Value)]) -> Reply {
    let tool_calls = calls
        .iter()
        .enumerate()
        .map(|(i, (name, args))| ToolCall { id: i.to_string(), name: (*name).into(), arguments: args.to_string() })
        .collect();
    Reply { tool_calls, ..Reply::default() }
}

struct Person {
    mode: Mode,
    answer: Answer,
    events: M<Vec<Event>>,
}

impl Frontend for Person {
    fn emit(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }
    fn ask(&self, _: Question) -> Answer {
        self.answer.clone()
    }
    fn mode(&self) -> Mode {
        self.mode
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

fn agent(root: &std::path::Path, replies: Vec<Reply>) -> Agent {
    Agent {
        model: Arc::new(Script(M::new(replies))),
        effort: Effort::Medium,
        max_tokens: 1000,
        replay_reasoning: false,
        tools: Toolbox::new(vec![Box::new(Read), Box::new(Write), Box::new(Shell::default())]),
        place: Place {
            root: root.into(),
            interrupt: Interrupt::default(),
            budget: Budget::default(),
            model: String::new(),
            effort: crate::model::Effort::Medium,
            request: String::new(),
            background: None,
        },
        permissions: Arc::new(Mutex::new(Permissions::default())),
        ends_turns: false,
        limits: None,
    }
}

#[test]
fn older_history_is_summarized_once_and_the_full_history_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let mut agent = agent(tmp.path(), vec![words("The file was checked."), words("Done."), words("Still done.")]);
    agent.place.budget.compact_after_tokens = 1_000;
    let frontend = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::default() };
    let mut conversation = Conversation::new("instructions");
    conversation.push_user("Check a file");
    let old = "old ".repeat(1_000);
    conversation.push_reply(&words(&old), false);

    let first = agent.turn(&mut conversation, "What was checked?", &frontend);
    assert_eq!(first.stats.model_calls, 2);
    let summary = conversation.summary.as_ref().unwrap();
    assert_eq!(summary.text, "The file was checked.");
    assert_eq!(conversation.messages()[2]["content"], old);
    let prompt = conversation.prompt(agent.place.budget, 3);
    assert_eq!(prompt.len(), 4);
    assert!(prompt[1]["content"].as_str().unwrap().contains(&summary.text));
    assert_eq!(prompt[2]["content"], "What was checked?");
    assert_eq!(prompt[3]["content"], "Done.");

    let next = agent.turn(&mut conversation, "Anything else?", &frontend);
    assert_eq!(next.stats.model_calls, 1);
    conversation.truncate(2);
    assert!(conversation.summary.is_none());
}

#[test]
fn the_hooks_after_an_edit_and_at_a_turns_end_run_and_say_what_came_of_them() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![
        calls(&[("write", serde_json::json!({"path": "a.txt", "content": "hi"}))]),
        calls(&[("read", serde_json::json!({"path": "a.txt"}))]),
        words("Done."),
    ];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut agent = agent(tmp.path(), replies);
    agent.permissions.lock().unwrap().hooks = crate::hooks::Hooks {
        after_edit: vec!["echo \"$KLEENE_TOOL formatted $KLEENE_FILE\"".into()],
        turn_end: vec!["echo $KLEENE_TOOL >> ends; echo broken; exit 1".into()],
        ..Default::default()
    };
    let ends = || std::fs::read_to_string(tmp.path().join("ends")).unwrap_or_default();
    let mut conversation = Conversation::new("s");
    // (Not an agent in the background: its end is no turn of the person's.)
    agent.turn(&mut conversation, "write a.txt", &person);
    assert_eq!(ends(), "");
    agent.ends_turns = true;
    assert_eq!(agent.turn(&mut conversation, "thanks", &person).status, Status::Done);
    assert_eq!(ends(), "turn_end\n");
    let told: Vec<&str> =
        conversation.messages().iter().filter(|m| m["role"] == "tool").filter_map(|m| m["content"].as_str()).collect();
    assert!(told[0].ends_with("\n\nWrite formatted a.txt"), "{told:?}");
    assert!(!told[1].contains("formatted"), "a read is no edit: {told:?}");
    let events = person.events.lock().unwrap();
    let notes: Vec<(Tone, &str)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Note { tone, text } => Some((*tone, text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(notes[0], (Tone::Info, "Write formatted a.txt"));
    assert!(notes[1].0 == Tone::Warning && notes[1].1.ends_with("broken"), "{notes:?}");
}

#[test]
fn the_agent_calls_tools_until_it_answers_in_words() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![
        calls(&[("write", serde_json::json!({"path": "a.txt", "content": "hi"}))]),
        calls(&[("read", serde_json::json!({"path": "a.txt"}))]),
        words("Wrote a.txt."),
    ];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "write a.txt", &person);
    assert_eq!(result.status, Status::Done);
    assert_eq!(result.answer, "Wrote a.txt.");
    assert_eq!(result.files_changed, ["a.txt"]);
    assert_eq!((result.stats.model_calls, result.stats.tool_calls), (3, 2));
    let events = person.events.lock().unwrap();
    assert!(matches!(events.last(), Some(Event::TurnFinished { .. })));
}

#[test]
fn auto_thinks_through_the_first_step_and_the_one_after_a_failed_call() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![
        calls(&[("read", serde_json::json!({"path": "missing.txt"}))]),
        calls(&[("write", serde_json::json!({"path": "a.txt", "content": "hi"}))]),
        calls(&[("read", serde_json::json!({"path": "a.txt"}))]),
        words("Done."),
    ];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut agent = agent(tmp.path(), replies);
    agent.effort = Effort::Auto;
    agent.turn(&mut Conversation::new("s"), "write a.txt", &person);
    let events = person.events.lock().unwrap();
    let efforts: Vec<Effort> = events
        .iter()
        .filter_map(|e| match e {
            Event::ModelStarted { effort, .. } => Some(*effort),
            _ => None,
        })
        .collect();
    // (First; after the read that failed; after a write and a read that went well.)
    assert_eq!(efforts, [Effort::Medium, Effort::Medium, Effort::Low, Effort::Low]);
}

/// A model that works through a turn at one effort, as Claude Code and Codex do.
struct OneEffort(Script);

impl Model for OneEffort {
    fn name(&self) -> &'static str {
        "one-effort"
    }
    fn turn_effort(&self) -> Option<Effort> {
        Some(Effort::High)
    }
    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &crate::Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        self.0.complete(request, interrupt, on)
    }
}

#[test]
fn auto_is_one_effort_for_a_turn_where_the_model_cannot_change_it_and_a_named_one_stays() {
    for (asked, worked) in [(Effort::Auto, Effort::High), (Effort::Low, Effort::Low)] {
        let tmp = tempfile::tempdir().unwrap();
        let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
        let mut agent = agent(tmp.path(), Vec::new());
        let replies = vec![calls(&[("read", serde_json::json!({"path": "missing.txt"}))]), words("Done.")];
        agent.model = Arc::new(OneEffort(Script(M::new(replies))));
        agent.effort = asked;
        agent.turn(&mut Conversation::new("s"), "read it", &person);
        let events = person.events.lock().unwrap();
        let efforts = events.iter().filter_map(|e| match e {
            Event::ModelStarted { effort, .. } => Some(*effort),
            _ => None,
        });
        assert_eq!(efforts.collect::<Vec<_>>(), [worked, worked]);
    }
}

#[test]
fn a_bare_no_stops_the_turn_and_the_calls_after_it_never_run() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![calls(&[
        ("shell", serde_json::json!({"command": "touch one"})),
        ("shell", serde_json::json!({"command": "touch two"})),
    ])];
    let person = Person { mode: Mode::Manual, answer: Answer::No { say: None }, events: M::new(Vec::new()) };
    let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "touch", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::Refused)));
    assert!(!tmp.path().join("one").exists() && !tmp.path().join("two").exists());
}

/// A person who says yes and then stops the turn, as Esc pressed while the command runs.
struct Stops(Interrupt);

impl Frontend for Stops {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        self.0.raise();
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        Mode::Manual
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_turn_stopped_while_a_tool_runs_runs_no_call_after_it() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![calls(&[
        ("shell", serde_json::json!({"command": "touch one"})),
        ("shell", serde_json::json!({"command": "touch two"})),
    ])];
    let mut agent = agent(tmp.path(), replies);
    let person = Stops(agent.place.interrupt.clone());
    let result = agent.turn(&mut Conversation::new("s"), "touch", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::Cancelled)));
    assert!(!tmp.path().join("two").exists(), "the call after the stop never ran");
}

/// A person in plan mode who approves the plan, and lets the agent work in auto mode.
struct Approves(M<Mode>, M<Vec<String>>);

impl Frontend for Approves {
    fn emit(&self, _: Event) {}
    fn ask(&self, question: Question) -> Answer {
        self.1.lock().unwrap().extend(question.plan);
        *self.0.lock().unwrap() = Mode::Auto;
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        *self.0.lock().unwrap()
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn plan_mode_changes_nothing_until_the_plan_is_approved_and_then_does_it_in_the_same_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let write = |path: &str| calls(&[("write", serde_json::json!({"path": path, "content": "hi"}))]);
    let replies = vec![
        write("early.txt"),
        calls(&[(plan::NAME, serde_json::json!({"plan": "1. Write a.txt"}))]),
        write("a.txt"),
        words("Done."),
    ];
    let mut agent = agent(tmp.path(), replies);
    agent.tools.add(Box::new(plan::PresentPlan));
    let person = Approves(M::new(Mode::Plan), M::new(Vec::new()));
    let mut conversation = Conversation::new("s");
    let result = agent.turn(&mut conversation, "write a.txt", &person);
    assert_eq!((result.status, result.files_changed), (Status::Done, vec!["a.txt".to_string()]));
    assert!(!tmp.path().join("early.txt").exists());
    assert_eq!(*person.1.lock().unwrap(), ["1. Write a.txt"]);
    assert!(conversation.messages()[1]["content"].as_str().unwrap().contains("Plan mode is on"));
    assert!(agent.tools.schemas().to_string().contains(plan::NAME));
    agent.turn(&mut conversation, "thanks", &person);
    assert!(!agent.tools.schemas().to_string().contains(plan::NAME), "offered in plan mode alone");
}

/// A model the person stops while it answers.
struct Cut;

impl Model for Cut {
    fn name(&self) -> &'static str {
        "cut"
    }
    fn complete(&self, _: &Request<'_>, _: &crate::Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        Ok(Reply { interrupted: true, ..Reply::default() })
    }
}

#[test]
fn a_turn_stopped_while_the_model_answers_is_cancelled_not_done() {
    let tmp = tempfile::tempdir().unwrap();
    let mut agent = agent(tmp.path(), Vec::new());
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut conversation = Conversation::new("s");
    assert_eq!(agent.turn(&mut conversation, "hello", &person).answer, "(nothing more)");
    agent.model = Arc::new(Cut);
    let result = agent.turn(&mut conversation, "delete it all", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::Cancelled)));
    assert_eq!(result.answer, "", "not the answer of the turn before");
    let last = conversation.messages().last().unwrap();
    assert!(last["content"].as_str().unwrap().contains("stopped this request"));
}

/// A person who writes once, while the agent works.
struct Writes(M<Vec<String>>);

impl Frontend for Writes {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[test]
fn a_model_that_goes_on_without_a_word_to_the_person_is_reminded_once() {
    let read = |path: &str| calls(&[("read", serde_json::json!({"path": path}))]);
    let spoken = |path: &str| Reply { content: "I will.".into(), ..read(path) };
    for (first, reminders) in [(read("a"), 1), (spoken("a"), 0)] {
        let tmp = tempfile::tempdir().unwrap();
        let replies = vec![first, read("b"), words("Done.")];
        let person = Writes(M::new(vec!["and the tests".into()]));
        let mut conversation = Conversation::new("s");
        let result = agent(tmp.path(), replies).turn(&mut conversation, "work", &person);
        assert_eq!(result.status, Status::Done);
        let said = |what: &str| conversation.messages().iter().filter(|m| m["content"] == what).count();
        assert_eq!(said(UNANSWERED), reminders);
    }
}

#[test]
fn a_model_that_leaves_its_task_list_behind_is_reminded_of_it() {
    for (done, reminders) in [(false, 1), (true, 0)] {
        let tmp = tempfile::tempdir().unwrap();
        let list = serde_json::json!({"items": [{"text": "read", "done": done}]});
        let mut replies = vec![calls(&[("todo", list)])];
        replies.extend((0..LIST_STALE).map(|i| calls(&[("read", serde_json::json!({"path": format!("{i}")}))])));
        replies.push(words("Done."));
        let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
        let mut conversation = Conversation::new("s");
        agent(tmp.path(), replies).turn(&mut conversation, "work", &person);
        let said = conversation.messages().iter().filter(|m| m["content"] == STALE_LIST).count();
        assert_eq!(said, reminders);
    }
}

#[test]
fn a_turn_takes_as_many_steps_as_its_work() {
    let tmp = tempfile::tempdir().unwrap();
    let mut replies: Vec<Reply> =
        (0..300).map(|i| calls(&[("read", serde_json::json!({"path": format!("{i}.txt")}))])).collect();
    replies.push(words("Read them all."));
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "read them", &person);
    assert_eq!((result.status, result.answer.as_str()), (Status::Done, "Read them all."));
    assert_eq!(result.stats.tool_calls, 300);
}

#[test]
fn the_same_call_made_again_and_again_is_not_run_again() {
    let tmp = tempfile::tempdir().unwrap();
    let echo = || calls(&[("shell", serde_json::json!({"command": "echo x >> log"}))]);
    let replies = vec![echo(), echo(), echo(), echo(), words("done")];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "log", &person);
    assert_eq!(result.status, Status::Done);
    assert_eq!(std::fs::read_to_string(tmp.path().join("log")).unwrap(), "x\nx\n");
}

#[test]
fn a_call_made_again_is_run_again_when_it_says_something_new_or_took_its_time() {
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    // (A check asked again: what it says changes, as a build's state does.)
    let tmp = tempfile::tempdir().unwrap();
    let asked = || calls(&[("shell", serde_json::json!({"command": "echo x >> log; wc -l < log"}))]);
    let replies = vec![asked(), asked(), asked(), asked(), words("done")];
    agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "watch", &person);
    assert_eq!(std::fs::read_to_string(tmp.path().join("log")).unwrap().lines().count(), 4);
    // (A call that waited, and says the same: it waits again.)
    let tmp = tempfile::tempdir().unwrap();
    let wait = format!("sleep {}; echo x >> log", WAITED.as_secs_f32() + 0.1);
    let waited = || calls(&[("shell", serde_json::json!({"command": wait}))]);
    let replies = vec![waited(), waited(), waited(), words("done")];
    agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "wait", &person);
    assert_eq!(std::fs::read_to_string(tmp.path().join("log")).unwrap().lines().count(), 3);
}

/// A model chosen for each turn, which keeps what it is told of how the turn went.
struct Told(Arc<Script>, Arc<M<Vec<Option<String>>>>);

impl Model for Told {
    fn name(&self) -> &'static str {
        "told"
    }
    fn for_turn(&self, _: &[Value], _: &Interrupt) -> Option<crate::model::ForTurn> {
        let model = Arc::new(Told(Arc::clone(&self.0), Arc::clone(&self.1)));
        Some(crate::model::ForTurn { model, usage: None, note: Some("strong takes over".into()) })
    }
    fn worked(&self, failure: Option<&str>) {
        self.1.lock().unwrap().push(failure.map(String::from));
    }
    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &crate::Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        self.0.complete(request, interrupt, on)
    }
}

#[test]
fn the_turn_s_model_is_told_whether_it_failed_at_the_work_and_the_person_who_takes_over() {
    let write = |path: &str| calls(&[("write", serde_json::json!({"path": path, "content": "x"}))]);
    let check = |command: &str| calls(&[("shell", serde_json::json!({"command": command}))]);
    let tries = || ["a", "b", "c"].map(|path| [write(path), check("sh -c 'exit 1'")]).into_iter().flatten();
    let again = || (0..4).map(|_| calls(&[("read", serde_json::json!({"path": "a"}))]));
    let done = || std::iter::once(words("That is all."));
    let failed = "`sh -c 'exit 1'` failed 3 times, each after an edit";
    for (replies, told) in [
        (tries().chain(done()).collect::<Vec<_>>(), vec![Some(failed.to_string())]),
        (again().chain(done()).collect(), vec![Some("it made the same call again and again, Read(a)".into())]),
        (std::iter::once(write("a")).chain(done()).collect(), vec![None]),
        (done().collect(), Vec::new()),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
        let mut agent = agent(tmp.path(), Vec::new());
        let heard = Arc::new(M::new(Vec::new()));
        agent.model = Arc::new(Told(Arc::new(Script(M::new(replies))), Arc::clone(&heard)));
        agent.turn(&mut Conversation::new("s"), "work", &person);
        assert_eq!(*heard.lock().unwrap(), told);
        let events = person.events.lock().unwrap();
        let noted = |e: &&Event| matches!(e, Event::Note { tone: Tone::Info, text } if text == "strong takes over");
        assert_eq!(events.iter().filter(noted).count(), 1);
    }
}

/// A reply the server cut at the token limit.
fn cut(reply: Reply) -> Reply {
    Reply { finish: Some("length".into()), ..reply }
}

#[test]
fn an_answer_cut_off_at_the_token_limit_goes_on_and_is_one_answer() {
    let tmp = tempfile::tempdir().unwrap();
    // (A cut while it still thought gives no words at all.)
    let replies = vec![cut(words("")), cut(words("One, tw")), words("o, three.")];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut conversation = Conversation::new("s");
    let result = agent(tmp.path(), replies).turn(&mut conversation, "count", &person);
    assert_eq!((result.status, result.answer.as_str()), (Status::Done, "One, two, three."));
    let events = person.events.lock().unwrap();
    let said: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Answer { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(said, ["One, two, three."]);
    let messages = conversation.messages();
    assert!(messages.iter().all(|m| m["role"] != "assistant" || m["content"] != ""), "no empty reply: {messages:?}");
    assert!(messages[4]["content"].as_str().unwrap().contains("cut off"), "{messages:?}");
}

#[test]
fn an_answer_cut_off_is_not_joined_to_the_answer_to_a_message_written_meanwhile() {
    struct WritesLate(M<(u32, Vec<String>)>);
    impl Frontend for WritesLate {
        fn emit(&self, event: Event) {
            if let Event::Answer { text } = event {
                self.0.lock().unwrap().1.push(text);
            }
        }
        fn ask(&self, _: Question) -> Answer {
            Answer::Yes
        }
        fn mode(&self) -> Mode {
            Mode::Auto
        }
        fn said(&self) -> Vec<String> {
            let mut asked = self.0.lock().unwrap();
            asked.0 += 1;
            if asked.0 == 2 { vec!["in French".into()] } else { Vec::new() }
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let person = WritesLate(M::new((0, Vec::new())));
    let replies = vec![cut(words("One, tw")), words("Un, deux.")];
    let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "count", &person);
    assert_eq!(result.answer, "Un, deux.");
    assert_eq!(person.0.lock().unwrap().1, ["One, tw", "Un, deux."]);
}

#[test]
fn a_call_cut_off_inside_its_arguments_never_runs_and_the_whole_one_before_it_does() {
    let tmp = tempfile::tempdir().unwrap();
    let mut reply = calls(&[
        ("write", serde_json::json!({"path": "whole.txt", "content": "hi"})),
        ("write", serde_json::json!({"path": "cut.txt", "content": "half of it"})),
    ]);
    reply.tool_calls[1].arguments = r#"{"path": "cut.txt", "content": "half"#.into();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut conversation = Conversation::new("s");
    let result = agent(tmp.path(), vec![cut(reply), words("Done.")]).turn(&mut conversation, "write both", &person);
    assert_eq!((result.status, result.files_changed), (Status::Done, vec!["whole.txt".to_string()]));
    assert!(!tmp.path().join("cut.txt").exists(), "half a file was written");
    let messages = conversation.messages();
    assert!(messages[4]["content"].as_str().unwrap().contains("cut off"), "{messages:?}");
    // (An endpoint that reads the arguments back as JSON refuses the whole conversation for a broken one.)
    let kept = messages[2]["tool_calls"][1]["function"]["arguments"].as_str().unwrap();
    assert!(serde_json::from_str::<Value>(kept).is_ok(), "{kept}");
}

#[test]
fn a_model_cut_off_again_and_again_is_not_asked_forever_and_the_turn_says_so() {
    let half_a_call = || {
        let mut reply = calls(&[("write", Value::Null)]);
        reply.tool_calls[0].arguments = r#"{"path": "a.txt", "content": "half"#.into();
        cut(reply)
    };
    for (replies, answer) in [
        ((0..9).map(|_| cut(words("more "))).collect::<Vec<_>>(), "more more more more "),
        ((0..9).map(|_| half_a_call()).collect(), ""),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
        let result = agent(tmp.path(), replies).turn(&mut Conversation::new("s"), "go", &person);
        assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::CutOff)));
        assert!(result.reason.as_deref().unwrap().contains("cut off"), "{:?}", result.reason);
        assert_eq!((result.stats.model_calls, result.answer.as_str()), (MOST_CUTS, answer));
        assert!(!tmp.path().join("a.txt").exists());
        let events = person.events.lock().unwrap();
        let said = events.iter().filter(|e| matches!(e, Event::Answer { text } if text == answer)).count();
        assert_eq!(said, usize::from(!answer.is_empty()), "what there is of it is shown once");
    }
}

#[test]
fn a_call_written_as_text_is_no_answer_and_the_model_makes_it_again() {
    let broken = r#"{"name":"shell","args":{"command":"ls && read<|tool|>{"name":"read","args":{"path":"a.txt"}}"#;
    let tmp = tempfile::tempdir().unwrap();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let write = calls(&[("write", serde_json::json!({"path": "a.txt", "content": "hi"}))]);
    let mut conversation = Conversation::new("s");
    let result = agent(tmp.path(), vec![words(broken), write, words("Done.")]).turn(&mut conversation, "go", &person);
    assert_eq!((result.status, result.answer.as_str()), (Status::Done, "Done."));
    assert!(tmp.path().join("a.txt").exists());
    assert!(!conversation.messages().iter().any(|m| m["content"] == broken));
    let shown = |text: &str| {
        person.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Answer { text: t } if t == text)).count()
    };
    assert_eq!((shown(broken), shown("Done.")), (0, 1));
    // (Again and again: taken for the answer in the end, not asked forever.)
    let result = agent(tmp.path(), (0..9).map(|_| words(broken)).collect::<Vec<_>>()).turn(
        &mut Conversation::new("s"),
        "go",
        &person,
    );
    assert_eq!((result.status, result.stats.model_calls), (Status::Done, MOST_WRITTEN + 1));
    assert_eq!(shown(broken), 1);
    // (JSON the person asked for is an answer, a word in it that is a tool's name or not.)
    for data in [
        r#"{"name": "demo", "mode": "read"}"#,
        r#"{"name": "shell", "version": "0.2"}"#,
        "```json\n{\"name\": \"shell\", \"args\": {\"command\": \"ls\"}}\n```",
    ] {
        let result = agent(tmp.path(), vec![words(data)]).turn(&mut Conversation::new("s"), "go", &person);
        assert_eq!((result.answer.as_str(), result.stats.model_calls), (data, 1));
    }
}

#[test]
fn a_turn_stops_at_the_model_calls_the_message_may_take_and_a_new_message_has_them_again() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![
        calls(&[("write", serde_json::json!({"path": "a.txt", "content": "hi"}))]),
        calls(&[("read", serde_json::json!({"path": "a.txt"}))]),
        words("Wrote a.txt."),
    ];
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let mut agent = agent(tmp.path(), replies);
    let limits = Arc::new(Limits::new(Some(2), None));
    agent.limits = Some(Arc::clone(&limits));
    let mut conversation = Conversation::new("s");
    let result = agent.turn(&mut conversation, "write a.txt", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::MaxTurns)));
    let why = "the work on this message made 2 model calls, the most it may (max_turns)";
    assert_eq!(result.reason.as_deref(), Some(why));
    // (What the two replies called was paid for: it ran.)
    assert_eq!((result.stats.model_calls, result.stats.tool_calls), (2, 2));
    assert_eq!(result.files_changed, ["a.txt"]);
    // (As `kleene run --json` prints it.)
    let finished = serde_json::to_value(person.events.lock().unwrap().last().unwrap()).unwrap();
    assert_eq!(finished["type"], "turn_finished");
    assert_eq!((&finished["result"]["status"], &finished["result"]["stop"]), (&"stopped".into(), &"max_turns".into()));
    assert_eq!(finished["result"]["reason"], why);
    let told = conversation.messages().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(told.contains("the run's limit was reached"), "{told}");
    // (A turn the run starts itself for the same message, on a background agent's report, has no call left.)
    let report = agent.turn(&mut conversation, "Agent 1 finished.", &person);
    assert_eq!((report.stop, report.stats.model_calls), (Some(Stop::MaxTurns), 0));
    limits.new_message();
    let next = agent.turn(&mut conversation, "go on", &person);
    assert_eq!((next.status, next.answer.as_str()), (Status::Done, "Wrote a.txt."));
}

#[test]
fn the_model_calls_of_the_agents_of_one_chat_count_together() {
    let tmp = tempfile::tempdir().unwrap();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let read = || calls(&[("read", serde_json::json!({"path": "missing.txt"}))]);
    let limits = Arc::new(Limits::new(Some(3), None));
    let mut background = agent(tmp.path(), vec![read(), words("Found nothing.")]);
    let mut main = agent(tmp.path(), vec![read(), words("Never said.")]);
    (background.limits, main.limits) = (Some(Arc::clone(&limits)), Some(limits));
    let report = background.turn(&mut Conversation::new("s"), "look", &person);
    assert_eq!((report.status, report.stats.model_calls), (Status::Done, 2));
    // (The background agent took two of the three: the main agent has one.)
    let result = main.turn(&mut Conversation::new("s"), "go", &person);
    assert_eq!((result.stop, result.stats.model_calls), (Some(Stop::MaxTurns), 1));
}

/// A model whose replies say what they cost, where a cost is given; it keeps what each request said is left.
struct Priced {
    replies: M<Vec<(Reply, Option<f64>)>>,
    left: M<Vec<Option<f64>>>,
}

impl Model for Priced {
    fn name(&self) -> &'static str {
        "priced"
    }
    fn complete(
        &self,
        request: &Request<'_>,
        _: &crate::Interrupt,
        _: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        self.left.lock().unwrap().push(request.left_usd);
        let (reply, cost_usd) = self.replies.lock().unwrap().remove(0);
        Ok(Reply { usage: Some(Usage { prompt: 100, completion: 10, cost_usd, ..Usage::default() }), ..reply })
    }
}

fn priced(root: &std::path::Path, budget: f64, replies: Vec<(Reply, Option<f64>)>) -> (Agent, Arc<Priced>) {
    let model = Arc::new(Priced { replies: M::new(replies), left: M::new(Vec::new()) });
    let mut agent = agent(root, Vec::new());
    agent.model = Arc::clone(&model) as Arc<dyn Model>;
    agent.limits = Some(Arc::new(Limits::new(None, Some(budget))));
    (agent, model)
}

#[test]
fn a_turn_stops_when_the_run_has_spent_its_budget_by_what_the_calls_said_they_cost() {
    let tmp = tempfile::tempdir().unwrap();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let read = |path: &str| (calls(&[("read", serde_json::json!({"path": path}))]), Some(0.25));
    let replies = vec![read("a.txt"), read("b.txt"), read("c.txt"), (words("Never said."), None)];
    let (mut agent, model) = priced(tmp.path(), 0.75, replies);
    let mut conversation = Conversation::new("s");
    let result = agent.turn(&mut conversation, "look", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::MaxBudget)));
    let why = "the run spent $0.7500 of its budget of $0.75 (max_budget_usd)";
    assert_eq!(result.reason.as_deref(), Some(why));
    // (The call that passed the budget was the last; its calls ran.)
    assert_eq!((result.stats.model_calls, result.stats.tool_calls), (3, 3));
    assert_eq!(result.stats.cost_usd, Some(0.75));
    // (Each call was told what was left, for an agent that keeps to a budget itself.)
    assert_eq!(*model.left.lock().unwrap(), [Some(0.75), Some(0.5), Some(0.25)]);
    let events = person.events.lock().unwrap();
    let costs: Vec<Option<f64>> = events
        .iter()
        .filter_map(|e| match e {
            Event::ModelUsage { cost_usd, .. } => Some(*cost_usd),
            _ => None,
        })
        .collect();
    assert_eq!(costs, [Some(0.25); 3]);
    let finished = serde_json::to_value(events.last().unwrap()).unwrap();
    assert_eq!(finished["result"]["stop"], "max_budget_usd");
    assert_eq!(finished["result"]["stats"]["cost_usd"], 0.75);
    drop(events);
    // (Money spent is spent: a further message of the run has none, and no call is made for it.)
    agent.limits.as_ref().unwrap().new_message();
    let next = agent.turn(&mut conversation, "go on", &person);
    assert_eq!((next.stop, next.stats.model_calls, next.stats.cost_usd), (Some(Stop::MaxBudget), 0, None));
}

#[test]
fn an_answer_that_passes_the_budget_is_the_answer_and_a_model_s_own_stop_at_the_budget_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let (mut agent, _) = priced(tmp.path(), 0.25, vec![(words("All done."), Some(0.5))]);
    let result = agent.turn(&mut Conversation::new("s"), "do it", &person);
    assert_eq!((result.status, result.answer.as_str()), (Status::Done, "All done."));
    assert_eq!(result.stats.cost_usd, Some(0.5));
    // (Claude Code says its cost as its own turn ends, and ends it at what was left: its words so far are
    // no answer.)
    let half = Reply { finish: Some(crate::model::OUT_OF_BUDGET.into()), ..words("I have read one file so far.") };
    let replies = vec![(calls(&[("read", serde_json::json!({"path": "missing.txt"}))]), None), (half, Some(0.5))];
    let (mut agent, model) = priced(tmp.path(), 0.25, replies);
    let result = agent.turn(&mut Conversation::new("s"), "do it", &person);
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(Stop::MaxBudget)));
    assert_eq!(result.reason.as_deref(), Some("the run spent $0.5000 of its budget of $0.25 (max_budget_usd)"));
    assert_eq!((result.answer.as_str(), result.stats.cost_usd), ("I have read one file so far.", Some(0.5)));
    // (With nothing told of its cost, the whole budget was still left for the second call.)
    assert_eq!(*model.left.lock().unwrap(), [Some(0.25), Some(0.25)]);
}

#[test]
fn with_no_limits_no_request_is_given_a_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let person = Person { mode: Mode::Auto, answer: Answer::Yes, events: M::new(Vec::new()) };
    let (mut agent, model) = priced(tmp.path(), 1.0, vec![(words("Hi."), Some(9.0))]);
    agent.limits = None;
    let result = agent.turn(&mut Conversation::new("s"), "hi", &person);
    // (The cost is told all the same.)
    assert_eq!((result.status, result.stats.cost_usd), (Status::Done, Some(9.0)));
    assert_eq!(*model.left.lock().unwrap(), [None]);
}
