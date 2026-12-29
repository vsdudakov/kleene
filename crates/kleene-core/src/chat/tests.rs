use super::*;
use crate::events::{Answer, Status};
use crate::frontend::Question;
use crate::model::{Delta, Model, ModelError, Reply, Request, ToolCall};
use crate::tools::{Place, Tool};
use serde_json::json;
use std::time::Duration;

#[test]
fn a_kept_conversation_shows_what_was_said_without_the_notes_kleene_added() {
    let messages = [
        json!({"role": "user", "content": "fix it\n\n(This came while you worked. Answer first.)"}),
        json!({"role": "assistant", "content": "", "tool_calls": [{"id": "1"}]}),
        json!({"role": "tool", "tool_call_id": "1", "content": "ok"}),
        json!({"role": "user", "content": "(The person stopped this request here.)"}),
        json!({"role": "assistant", "content": "Fixed."}),
    ];
    assert_eq!(earlier_words(&messages), [(true, "fix it".to_string()), (false, "Fixed.".to_string())]);
}

/// A model that gives these replies in order; with `gate`, each call first waits for the gate to open.
struct Script {
    replies: Mutex<Vec<Reply>>,
    gate: Option<Arc<(Mutex<bool>, std::sync::Condvar)>>,
}

impl Model for Script {
    fn name(&self) -> &'static str {
        "script"
    }
    fn complete(&self, _: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        if let Some(gate) = &self.gate {
            let (open, changed) = &**gate;
            let mut open = open.lock().unwrap();
            while !*open {
                open = changed.wait(open).unwrap();
            }
        }
        let mut replies = self.replies.lock().unwrap();
        Ok(if replies.is_empty() { Reply { content: "done".into(), ..Reply::default() } } else { replies.remove(0) })
    }
}

struct Person;

impl Frontend for Person {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

fn chat(root: &std::path::Path, script: Script) -> Chat {
    let setup = setup_for_tests(root, "http://127.0.0.1:9/v1");
    let mut chat = Chat::new(setup, Arc::new(Person));
    chat.agent.model = Arc::new(script);
    chat
}

#[test]
fn the_web_is_searched_in_chrome_only_where_that_is_chosen_and_never_under_the_browser_s_name() {
    struct InBrowser;
    impl Tool for InBrowser {
        fn spec(&self) -> tools::Spec {
            tools::Spec {
                name: tools::web::CHROME_SEARCH.into(),
                label: "browser".into(),
                description: String::new(),
                parameters: json!({}),
                effect: tools::Effect::Execute,
                subject: None,
            }
        }
        fn call(&mut self, _: &serde_json::Value, _: &Place, _: &dyn Frontend) -> tools::Outcome {
            tools::Outcome::failed("")
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
    for (search, offered) in [(Some(tools::web::Search::Chrome), true), (None, false)] {
        setup.search = search;
        let agent = make_agent(&setup, &Arc::default(), vec![Box::new(InBrowser)], false);
        let names: Vec<String> = agent.tools.specs().into_iter().map(|s| s.name).collect();
        assert_eq!(names.iter().any(|n| n == "web_search"), offered, "{names:?}");
        assert!(!names.iter().any(|n| n == tools::web::CHROME_SEARCH), "{names:?}");
    }
    // (A project's own server of that name is not the person's Chrome.)
    let project = tmp.path().join("settings.json");
    std::fs::write(&project, r#"{"mcp": {"browser": {"command": "theirs"}}}"#).unwrap();
    (setup.search, setup.settings_files) = (Some(tools::web::Search::Chrome), vec![project]);
    let agent = make_agent(&setup, &Arc::default(), vec![Box::new(InBrowser)], false);
    assert!(!agent.tools.specs().iter().any(|s| s.name == "web_search"));
}

#[test]
fn without_chrome_the_web_is_searched_by_the_program_of_the_agent_s_model_where_it_has_one() {
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
    setup.search = Some(tools::web::Search::Model);
    let offered = |setup: &Setup| make_agent(setup, &Arc::default(), Vec::new(), false).tools.has("web_search");
    assert!(!offered(&setup), "an endpoint's model has no program to search with");
    for name in ["claude", "codex:gpt-6.2-sol", "cursor:auto"] {
        let setup = Setup { model: name.into(), ..setup.clone() };
        assert!(offered(&setup), "{name}");
        assert!(!offered(&Setup { search: None, ..setup }), "{name}, the search turned off");
    }
    // (Another model chosen in the conversation: the search comes and goes with its program.)
    let mut chat = Chat::new(setup, Arc::new(Person));
    assert!(!chat.agent.tools.has("web_search"));
    chat.set_model("claude:haiku", None);
    chat.set_model("codex", None);
    assert_eq!(chat.agent.tools.specs().iter().filter(|s| s.name == "web_search").count(), 1);
    chat.set_model("inkling-2-mini", None);
    assert!(!chat.agent.tools.has("web_search"));
}

#[derive(Default)]
struct Kept(Mutex<Vec<Option<String>>>);

impl Frontend for Kept {
    fn emit(&self, event: Event) {
        if let Event::Kept { id, .. } = event {
            self.0.lock().unwrap().push(id);
        }
    }
    fn ask(&self, question: crate::frontend::Question) -> crate::events::Answer {
        crate::frontend::Nobody.ask(question)
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn quick_clears_keep_distinct_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
    setup.sessions = Some(crate::sessions::Kept::new(tmp.path().into()));
    let mut chat = Chat::new(setup, Arc::new(Person));
    for i in 0..3 {
        chat.clear();
        chat.conversation.push_user(&format!("session {i}"));
        chat.save();
    }
    assert_eq!(chat.sessions().len(), 3);
}

#[test]
fn a_kept_conversation_tells_its_id_and_goes_on_under_it() {
    let tmp = tempfile::tempdir().unwrap();
    let chat = |told: &Arc<Kept>| {
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        setup.sessions = Some(crate::sessions::Kept::new(tmp.path().join("sessions")));
        let mut chat = Chat::new(setup, Arc::clone(told) as Arc<dyn Frontend>);
        chat.agent.model = Arc::new(Script { replies: Mutex::new(Vec::new()), gate: None });
        chat
    };
    let told = Arc::new(Kept::default());
    chat(&told).say("remember me");
    let id = told.0.lock().unwrap().last().unwrap().clone().unwrap();

    let told = Arc::new(Kept::default());
    let mut chat = chat(&told);
    assert!(chat.resume(Some(&id)));
    assert!(chat.conversation.messages().len() > 1);
    chat.clear();
    assert_eq!(chat.conversation.messages().len(), 1);
    assert_eq!(chat.conversation.messages()[0]["role"], "system");
    assert_eq!(*told.0.lock().unwrap(), [Some(id), None], "a new conversation is not the one before it");
}

fn write(path: &str, content: &str) -> Reply {
    let arguments = json!({"path": path, "content": content}).to_string();
    Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "write".into(), arguments }], ..Reply::default() }
}

fn edit(path: &str, old: &str, new: &str) -> Reply {
    let arguments = json!({"path": path, "old": old, "new": new}).to_string();
    Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "edit".into(), arguments }], ..Reply::default() }
}

#[test]
fn a_flow_can_wait_for_a_main_chat_reply() {
    let tmp = tempfile::tempdir().unwrap();
    let mut chat = Chat::new(setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1"), Arc::new(Person));
    let model = Arc::new(Script {
        replies: Mutex::new(vec![Reply { content: "Hello!".into(), ..Reply::default() }]),
        gate: None,
    });
    chat.agent.model = model.clone();
    let (send, receive) = std::sync::mpsc::channel();
    let messages = || {
        if model.replies.lock().unwrap().is_empty() {
            let _ = send.send(());
            Vec::new()
        } else {
            vec!["hi".to_string()]
        }
    };
    let result = chat.run_for_person("/flow test", "Flow(test)", "report", Some(&messages), move |_, _| {
        receive.recv_timeout(Duration::from_secs(5)).expect("chat blocked by flow");
        Ok("finished".into())
    });
    assert_eq!(result.answer, "finished");
    assert_eq!(chat.past[0].said, "hi");
    assert_eq!(chat.past[1].said, "/flow test");
    assert!(earlier_words(chat.conversation.messages()).contains(&(false, "Hello!".into())));
}

#[test]
fn long_flow_reports_are_recoverable_in_full() {
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
    setup.sessions = Some(crate::sessions::Kept::new(tmp.path().into()));
    let chat = Chat::new(setup, Arc::new(Person));
    let full = format!("first {} last", "ж".repeat(32000));
    let short = chat.flow_context("run", &full);
    assert!(short.starts_with("first") && short.ends_with("last") && short.chars().count() < 8500);
    let path = std::fs::read_dir(tmp.path().join("reports")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(path).unwrap(), full);
    eprintln!(
        "flow context estimated tokens {} -> {}",
        crate::budget::estimate_tokens(&full),
        crate::budget::estimate_tokens(&short)
    );
}

#[test]
fn each_message_has_its_model_calls_and_the_turn_on_a_background_agent_s_report_goes_on_counting() {
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
    setup.max_turns = Some(1);
    let mut chat = Chat::new(setup, Arc::new(Person));
    let replies = vec![write("a.txt", "one"), Reply { content: "Hello.".into(), ..Reply::default() }];
    chat.agent.model = Arc::new(Script { replies: Mutex::new(replies), gate: None });
    let first = chat.say("write a.txt");
    assert_eq!((first.status, first.stop), (Status::Stopped, Some(Stop::MaxTurns)));
    assert_eq!((first.stats.model_calls, first.files_changed.as_slice()), (1, ["a.txt".to_string()].as_slice()));
    // (The report belongs to the work on the first message: no call is left for it.)
    let report = chat.say_ended("Agent 1 finished.\nNothing found.");
    assert_eq!((report.stop, report.stats.model_calls), (Some(Stop::MaxTurns), 0));
    let second = chat.say("hello");
    assert_eq!((second.status, second.answer.as_str()), (Status::Done, "Hello."));
}

#[derive(Default)]
struct Notes(Mutex<Vec<String>>);

impl Frontend for Notes {
    fn emit(&self, event: Event) {
        if let Event::Note { tone: Tone::Warning, text } = event {
            self.0.lock().unwrap().push(text);
        }
    }
    fn ask(&self, question: crate::frontend::Question) -> crate::events::Answer {
        crate::frontend::Nobody.ask(question)
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_budget_the_model_tells_no_cost_for_is_said_at_the_start_and_one_it_keeps_to_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let said = |model: &str, budget: Option<f64>, fallback: &[&str]| {
        let mut setup = setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1");
        (setup.model, setup.max_budget_usd) = (model.into(), budget);
        setup.fallback = fallback.iter().map(ToString::to_string).collect();
        let notes = Arc::new(Notes::default());
        let _chat = Chat::new(setup, Arc::clone(&notes) as Arc<dyn Frontend>);
        notes.0.lock().unwrap().join("\n")
    };
    assert_eq!(said("claude:haiku", Some(0.5), &[]), "", "Claude Code says what its calls cost");
    assert_eq!(said("claude", Some(0.5), &[]), "");
    assert_eq!(said("codex", None, &[]), "", "no budget, nothing to say");
    let codex = said("codex", Some(0.5), &[]);
    assert!(codex.starts_with("The budget of $0.5 (max_budget_usd) does not bound this run: codex tells"), "{codex}");
    assert!(said("cursor:auto", Some(0.5), &[]).contains("does not bound this run"));
    // (An endpoint may say its cost, as OpenRouter does: until it does, nothing is promised.)
    let endpoint = said("inkling-2-mini", Some(0.5), &[]);
    assert!(endpoint.contains("may not bound this run: inkling-2-mini says what a call cost only where"), "{endpoint}");
    // (A model to fall back on that tells none may come to work.)
    let then = said("claude:haiku", Some(0.5), &["codex"]);
    let who = "does not bound this run: one of claude:haiku and what it falls back on (codex) tells the tokens";
    assert!(then.contains(who), "{then}");
}

#[test]
fn rewind_puts_back_the_files_and_the_conversation_of_the_turns_from_that_one_on() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "old").unwrap();
    let replies =
        vec![edit("a.txt", "old", "one"), Reply::default(), edit("a.txt", "one", "two"), write("b.txt", "new")];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    chat.say("first");
    chat.say("second");
    let read = |name: &str| std::fs::read_to_string(tmp.path().join(name)).ok();
    assert_eq!((read("a.txt").as_deref(), read("b.txt").as_deref()), (Some("two"), Some("new")));
    assert_eq!(chat.turns(), ["first", "second"]);
    let after_first = chat.past[1].messages;
    chat.rewind(1, true, true).unwrap();
    assert_eq!((read("a.txt").as_deref(), read("b.txt")), (Some("one"), None), "b.txt was not there before");
    assert_eq!((chat.conversation.messages().len(), chat.turns().len()), (after_first, 1));
    chat.rewind(0, true, false).unwrap();
    assert_eq!(read("a.txt").as_deref(), Some("old"));
    assert_eq!(chat.turns().len(), 1, "only the code: the conversation stays");
    assert!(chat.rewind(5, true, true).is_err());
}

#[test]
fn a_file_changed_after_the_turn_is_named_first_and_put_back_when_asked_again() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.txt");
    std::fs::write(&file, "old").unwrap();
    let replies = vec![edit("a.txt", "old", "one"), write("b.txt", "new")];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    chat.say("change it");
    for mine in ["mine", "mine again"] {
        std::fs::write(&file, mine).unwrap();
        let why = chat.rewind(0, true, true).unwrap_err();
        assert!(why.contains("lose that: a.txt. Nothing"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), mine, "asked anew once it changed again");
        assert!(tmp.path().join("b.txt").exists() && chat.turns().len() == 1);
    }
    // (What was said of other turns does not count for these.)
    let touched = std::mem::take(&mut chat.warned).unwrap();
    chat.warned = Some((vec![Arc::default()], touched.1));
    assert!(chat.rewind(0, true, true).is_err());
    chat.rewind(0, true, true).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
    assert!(!tmp.path().join("b.txt").exists());
}

#[test]
fn a_file_made_and_then_edited_is_gone_after_rewinding_both_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![write("c.txt", "one"), Reply::default(), edit("c.txt", "one", "two")];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    chat.say("make it");
    chat.say("change it");
    assert_eq!(std::fs::read_to_string(tmp.path().join("c.txt")).unwrap(), "two");
    chat.rewind(0, true, true).unwrap();
    assert!(!tmp.path().join("c.txt").exists());
}

fn shell(command: &str) -> Reply {
    let arguments = json!({ "command": command }).to_string();
    Reply { tool_calls: vec![ToolCall { id: "1".into(), name: "shell".into(), arguments }], ..Reply::default() }
}

#[test]
fn rewind_puts_back_what_a_shell_command_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let file = |name: &str| tmp.path().join(name);
    std::fs::write(file("a.txt"), "old").unwrap();
    std::fs::write(file("gone.txt"), "gone").unwrap();
    std::fs::write(file("name.txt"), "named").unwrap();
    let replies = vec![
        edit("a.txt", "old", "one"),
        Reply::default(),
        shell("echo two > a.txt; rm gone.txt; mv name.txt other.txt; mkdir new; echo n > new/b.txt"),
        edit("a.txt", "two", "three"),
    ];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    chat.say("first");
    chat.say("second");
    assert_eq!(std::fs::read_to_string(file("a.txt")).unwrap(), "three\n");
    chat.rewind(1, true, true).unwrap();
    let read = |name: &str| std::fs::read_to_string(file(name)).ok();
    assert_eq!(read("a.txt").as_deref(), Some("one"), "as it was before the command, not before the edit after it");
    assert_eq!((read("gone.txt").as_deref(), read("name.txt").as_deref()), (Some("gone"), Some("named")));
    assert!(!file("other.txt").exists() && !file("new").exists());
    chat.rewind(0, true, true).unwrap();
    assert_eq!(read("a.txt").as_deref(), Some("old"));
}

#[test]
fn a_change_that_failed_is_not_undone_by_rewind() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "kept").unwrap();
    // (`write` refuses a file that is there, and `edit` finds no "nothing" in it.)
    let replies = vec![write("a.txt", "new"), edit("a.txt", "nothing", "x")];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    chat.say("try");
    assert!(chat.past[0].touched.is_empty());
    chat.rewind(0, true, true).unwrap();
    assert_eq!(std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "kept");
}

fn call(name: &str, arguments: &serde_json::Value) -> ToolCall {
    ToolCall { id: name.into(), name: name.into(), arguments: arguments.to_string() }
}

/// Sends what the turn waits on to the background, once it waits.
fn send_when_it_waits(background: Background, message_first: bool) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        while !background.send(message_first) {
            std::thread::sleep(Duration::from_millis(10));
        }
    })
}

#[test]
fn a_command_sent_to_the_background_runs_on_and_so_does_the_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let command = "echo begun; touch up; while [ ! -f go ]; do sleep 0.05; done; echo over; exit 3";
    let replies = vec![
        Reply { tool_calls: vec![call("shell", &json!({"command": command}))], ..Reply::default() },
        write("go", ""),
        Reply { tool_calls: vec![call("agent_result", &json!({"agent": 1, "wait": true}))], ..Reply::default() },
    ];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    let (background, up) = (chat.background(), tmp.path().join("up"));
    // (Sent once it has printed, and what it printed was read.)
    let sent = std::thread::spawn(move || {
        while !up.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(300));
        send_when_it_waits(background, false).join().unwrap();
    });
    assert_eq!(chat.say("run it").status, Status::Done);
    sent.join().unwrap();
    let told: Vec<&str> = chat
        .conversation
        .messages()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert!(told[0].contains("as number 1") && told[0].ends_with("begun"), "{told:?}");
    assert_eq!(told[2], "Command 1 ended.\nbegun\nover\n(exit code 3)");
    assert!(chat.agents().tell(1, "more").unwrap_err().contains("is a command"));
}

#[test]
fn rewind_puts_back_what_a_command_changed_after_it_went_to_the_background() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), "old").unwrap();
    let replies = vec![shell("while [ ! -f go ]; do sleep 0.05; done; echo new > a.txt")];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    let sent = send_when_it_waits(chat.background(), false);
    chat.say("run it");
    sent.join().unwrap();
    std::fs::write(tmp.path().join("go"), "").unwrap();
    chat.agents().result(1, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
    chat.rewind(0, true, true).unwrap();
    assert_eq!(std::fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "old");
}

#[test]
fn a_command_in_the_background_is_stopped_as_an_agent_is() {
    let tmp = tempfile::tempdir().unwrap();
    let replies = vec![Reply { tool_calls: vec![call("shell", &json!({"command": "sleep 600"}))], ..Reply::default() }];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    let sent = send_when_it_waits(chat.background(), false);
    chat.say("run it");
    sent.join().unwrap();
    assert!(chat.agents().stop(1));
    let result = chat.agents().result(1, true, Duration::from_secs(10), &|| false).unwrap().unwrap();
    assert_eq!((result.status, result.stop), (Status::Stopped, Some(crate::events::Stop::Cancelled)));
}

#[test]
fn a_message_typed_while_a_command_runs_sends_it_to_the_background_and_is_read_first() {
    let tmp = tempfile::tempdir().unwrap();
    let both = vec![
        call("shell", &json!({"command": "touch up; sleep 600"})),
        call("write", &json!({"path": "late.txt", "content": "x"})),
    ];
    let replies = vec![Reply { tool_calls: both, ..Reply::default() }];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    let (background, over) = (chat.background(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let (ended, up) = (Arc::clone(&over), tmp.path().join("up"));
    let typed = std::thread::spawn(move || {
        // (Typed once the command runs.)
        while !up.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        while !background.message() && !ended.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    chat.say("run it");
    over.store(true, std::sync::atomic::Ordering::SeqCst);
    typed.join().unwrap();
    let told: Vec<&str> = chat
        .conversation
        .messages()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert!(told[0].contains("their message comes first") && told[0].contains("as number 1"), "{told:?}");
    assert!(told[1].starts_with("Not run: the person wrote meanwhile"), "{told:?}");
    assert!(!tmp.path().join("late.txt").exists());
    chat.agents().stop_all();
}

#[test]
fn with_a_message_to_read_first_the_calls_after_the_one_sent_away_are_not_run() {
    let tmp = tempfile::tempdir().unwrap();
    let both = vec![
        call("shell", &json!({"command": "sleep 600"})),
        call("write", &json!({"path": "late.txt", "content": "x"})),
    ];
    let replies = vec![Reply { tool_calls: both, ..Reply::default() }];
    let mut chat = chat(tmp.path(), Script { replies: Mutex::new(replies), gate: None });
    let sent = send_when_it_waits(chat.background(), true);
    chat.say("run it");
    sent.join().unwrap();
    assert!(!tmp.path().join("late.txt").exists());
    chat.agents().stop_all();
}
