use super::*;
use crate::budget::Budget;
use crate::events::Mode;
use crate::interrupt::Interrupt;

/// A server with one tool, `ticket`, that asks the person before it answers.
const STUB: &str = r#"
import json, sys
def send(m): print(json.dumps(m), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m or "method" not in m: continue
    if m["method"] == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "stub"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "ticket", "description": "Read a ticket", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        send({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": "looking"}})
        key = m["params"]["arguments"]["key"]
        meta = {"kleene/kind": "question"} if key.startswith("Q") else {}
        send({"jsonrpc": "2.0", "id": "q1", "method": "elicitation/create", "params": {"message": "May I?", "requestedSchema": {}, "_meta": meta}})
        answer = json.loads(sys.stdin.readline())
        content = answer["result"].get("content", {})
        said = (content.get("say") or content["answer"]) if answer["result"]["action"] == "accept" else "nobody"
        r = {"content": [{"type": "text", "text": "Ticket " + m["params"]["arguments"]["key"] + " (" + said + ", " + m["params"]["_meta"]["kleene/mode"] + ")"}]}
    else: r = {}
    send({"jsonrpc": "2.0", "id": m["id"], "result": r})
"#;

struct Yes(Mutex<Vec<Event>>);

impl Frontend for Yes {
    fn emit(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
    fn ask(&self, question: Question) -> Answer {
        if question.open { Answer::No { say: Some("blue".into()) } } else { Answer::Yes }
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_server_s_tool_is_called_and_it_may_ask_the_person_and_show_its_progress() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server {
        name: "tracker".into(),
        command: "python3".into(),
        args: vec!["-c".into(), STUB.into()],
        ..Server::default()
    };
    let (mut tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tools[0].spec().name, "tracker__ticket");
    let place = Place {
        root: tmp.path().into(),
        interrupt: Interrupt::default(),
        budget: Budget::default(),
        model: String::new(),
        effort: crate::model::Effort::Medium,
        request: String::new(),
        background: None,
    };
    let person = Yes(Mutex::new(Vec::new()));
    let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, &person);
    assert_eq!(outcome.for_model, "Ticket PROJ-1 (yes, auto)");
    assert!(matches!(&person.0.lock().unwrap()[0], Event::Note { text, .. } if text == "tracker: looking"));
    let nobody = tools[0].call(&json!({"key": "PROJ-2"}), &place, &crate::frontend::Nobody);
    assert_eq!(nobody.for_model, "Ticket PROJ-2 (nobody, ask)");
    // (A question in words: the person's words go back.)
    let asked = tools[0].call(&json!({"key": "Q-3"}), &place, &person);
    assert_eq!(asked.for_model, "Ticket Q-3 (blue, auto)");
}

/// A server that writes a line to the file named for each start, and whose `nap` sleeps as long as asked.
const STARTS: &str = r#"
import json, sys, time
open(sys.argv[1], "a").write("start\n")
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "tools/list": r = {"tools": [{"name": "nap", "inputSchema": {"type": "object"}}, {"name": "nod", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        time.sleep(m["params"]["arguments"].get("seconds", 0))
        r = {"content": [{"type": "text", "text": "rested"}]}
    else: r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

#[test]
fn a_call_after_one_that_was_stopped_is_to_the_server_started_anew_and_an_agent_starts_it_at_its_first_call() {
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    let server = Server {
        name: "bed".into(),
        command: "python3".into(),
        args: vec!["-c".into(), STARTS.into(), starts.to_string_lossy().into_owned()],
        ..Server::default()
    };
    let started = || std::fs::read_to_string(&starts).unwrap_or_default().lines().count();
    let (mut tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    let place = |interrupt: Interrupt| Place {
        root: tmp.path().into(),
        interrupt,
        budget: Budget::default(),
        model: String::new(),
        effort: crate::model::Effort::Medium,
        request: String::new(),
        background: None,
    };
    let nobody = crate::frontend::Nobody;
    let stopped = Interrupt::default().with_timeout(std::time::Duration::from_millis(300));
    let outcome = tools[0].call(&json!({"seconds": 30}), &place(stopped), &nobody);
    assert!(outcome.for_model.contains("stopped or timed out"), "{}", outcome.for_model);
    assert_eq!(started(), 1);
    // (Before, every call after it was told the server is disconnected, to the conversation's end.)
    let again = tools[1].call(&json!({}), &place(Interrupt::default()), &nobody);
    assert_eq!((again.for_model.as_str(), started()), ("rested", 2), "the other tool of the server shares it");
    assert_eq!(tools[0].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
    assert_eq!(started(), 2);
    // (An agent's own: nothing is started until it calls, and then once for the server's tools.)
    let mut own = afresh(&tools);
    assert_eq!((own.len(), started()), (2, 2));
    assert_eq!(own[1].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
    assert_eq!(own[0].call(&json!({}), &place(Interrupt::default()), &nobody).for_model, "rested");
    assert_eq!(started(), 3);
}

#[test]
fn a_call_makes_way_for_the_person_s_message_runs_on_in_the_background_and_its_server_ends_with_its_group() {
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    // (The server starts a program of its own, as `npx` does: it is stopped with the server.)
    let child = tmp.path().join("child");
    let script = format!(
        "import subprocess\nopen('{}', 'w').write(str(subprocess.Popen(['sleep', '600'], stdin=subprocess.DEVNULL, \
             stdout=subprocess.DEVNULL).pid))\n{STARTS}",
        child.display()
    );
    let server = Server {
        name: "bed".into(),
        command: "python3".into(),
        args: vec!["-c".into(), script, starts.to_string_lossy().into_owned()],
        ..Server::default()
    };
    let (mut tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    let agents =
        crate::agents::tests::agents_with(Arc::new(crate::agents::tests::Echo), Arc::new(crate::frontend::Nobody));
    let background = crate::background::Background::new(agents.clone(), 0);
    let place = Place {
        root: tmp.path().into(),
        interrupt: Interrupt::default(),
        budget: Budget::default(),
        model: String::new(),
        effort: crate::model::Effort::Medium,
        request: String::new(),
        background: Some(background.clone()),
    };
    let typed = std::thread::spawn(move || {
        while !background.message() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
    let started = std::time::Instant::now();
    let outcome = tools[0].call(&json!({"seconds": 1}), &place, &crate::frontend::Nobody);
    typed.join().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(900), "it did not wait for the call");
    assert!(outcome.for_model.contains("their message comes first") && outcome.for_model.contains("number 1"));
    let result = agents.result(1, true, std::time::Duration::from_secs(10), &|| false).unwrap().unwrap();
    assert!(result.answer.starts_with("rested"), "{}", result.answer);
    // (Its server's group goes with the server: nothing it started is left behind.)
    let pid = std::fs::read_to_string(&child).unwrap();
    let alive = || std::process::Command::new("kill").args(["-0", pid.trim()]).status().unwrap().success();
    assert!(alive());
    drop(tools);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while alive() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(!alive(), "the program the server started is stopped with it");
}

/// A person who answers yes once the test lets them, telling it when they are asked.
struct Slow(Mutex<std::sync::mpsc::Sender<()>>, Mutex<std::sync::mpsc::Receiver<()>>);
impl Frontend for Slow {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        self.0.lock().unwrap().send(()).unwrap();
        self.1.lock().unwrap().recv().unwrap();
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn a_call_whose_server_asks_the_person_goes_to_the_background_only_once_they_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server {
        name: "tracker".into(),
        command: "python3".into(),
        args: vec!["-c".into(), STUB.into()],
        ..Server::default()
    };
    let (mut tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    let ((asked, on_ask), (answer, answered)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
    let person: Arc<dyn Frontend> = Arc::new(Slow(Mutex::new(asked), Mutex::new(answered)));
    let agents = crate::agents::tests::agents_with(Arc::new(crate::agents::tests::Echo), Arc::clone(&person));
    let background = crate::background::Background::new(agents.clone(), 0);
    let place = Place {
        root: tmp.path().into(),
        interrupt: Interrupt::default(),
        budget: Budget::default(),
        model: String::new(),
        effort: crate::model::Effort::Medium,
        request: String::new(),
        background: Some(background.clone()),
    };
    let pressed = std::thread::spawn(move || {
        on_ask.recv().unwrap();
        assert!(background.send(false), "the call waits");
        // (Ctrl+B while the question waits: nothing goes to the background until the person answers.)
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(agents.list().is_empty(), "it went while its question waited");
        answer.send(()).unwrap();
        agents
    });
    let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, person.as_ref());
    let agents = pressed.join().unwrap();
    // (Answered, it goes, or has ended already: either way what came of it is the answer's.)
    let ended = if outcome.for_model.contains("as number 1") {
        agents.result(1, true, std::time::Duration::from_secs(10), &|| false).unwrap().unwrap().answer
    } else {
        outcome.for_model
    };
    assert!(ended.starts_with("Ticket PROJ-1 (yes, auto)"), "{ended}");
}

/// A person who takes this long to say yes.
struct Thinks(std::time::Duration);
impl Frontend for Thinks {
    fn emit(&self, _: Event) {}
    fn ask(&self, _: Question) -> Answer {
        std::thread::sleep(self.0);
        Answer::Yes
    }
    fn mode(&self) -> Mode {
        Mode::Auto
    }
    fn said(&self) -> Vec<String> {
        Vec::new()
    }
}

#[test]
fn the_time_the_person_takes_to_answer_a_server_s_question_is_not_the_call_s() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server {
        name: "tracker".into(),
        command: "python3".into(),
        args: vec!["-c".into(), STUB.into()],
        timeout: Some(2),
        ..Server::default()
    };
    let (mut tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    let place = Place {
        root: tmp.path().into(),
        interrupt: Interrupt::default(),
        budget: Budget::default(),
        model: String::new(),
        effort: crate::model::Effort::Medium,
        request: String::new(),
        background: None,
    };
    // (Before, the call was ended as out of time, and its server stopped, the moment the person answered.)
    let person = Thinks(std::time::Duration::from_millis(2500));
    let outcome = tools[0].call(&json!({"key": "PROJ-1"}), &place, &person);
    assert_eq!(outcome.for_model, "Ticket PROJ-1 (yes, auto)");
}

#[test]
fn a_call_stopped_while_another_holds_its_server_ends_at_once_and_sends_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server {
        name: "tracker".into(),
        command: "python3".into(),
        args: vec!["-c".into(), STUB.into()],
        ..Server::default()
    };
    let (tools, errors) = connect(&[server], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    let held = tools[0].connection.connection.lock().unwrap();
    let stop = Interrupt::default();
    let (slot, stopped) = (Arc::clone(&tools[0].connection), stop.clone());
    let call = std::thread::spawn(move || {
        call_on(&slot, std::path::Path::new("."), &json!({}), &stopped, &crate::frontend::Nobody, &Mutex::default())
            .for_model
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    stop.raise();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !call.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(call.is_finished(), "it ends while the other still holds the server");
    assert_eq!(call.join().unwrap(), "Stopped before it was sent: it did nothing.");
    drop(held);
}

#[test]
fn a_tool_sends_when_its_server_marks_it_or_the_settings_name_it() {
    let server = Server { name: "slack".into(), publishes: vec!["post".into()], ..Server::default() };
    let effect = |tool: Value| spec_of(&server, &tool).effect;
    assert_eq!(effect(json!({"name": "post"})), Effect::Publish);
    assert_eq!(effect(json!({"name": "dm", "_meta": {"kleene/publication": true}})), Effect::Publish);
    assert_eq!(effect(json!({"name": "fetch", "annotations": {"openWorldHint": true}})), Effect::Execute);
    assert_eq!(effect(json!({"name": "read", "annotations": {"readOnlyHint": true}})), Effect::Observe);
}

#[test]
fn servers_start_together_and_tools_keep_configuration_order() {
    let tmp = tempfile::tempdir().unwrap();
    let server = |name: &str, setup: &str| Server {
        name: name.into(),
        command: "python3".into(),
        args: vec!["-c".into(), format!("import os, sys, time\n{setup}\n{STUB}")],
        ..Server::default()
    };
    let first = server(
        "first",
        r#"
deadline = time.monotonic() + 5
while not os.path.exists("ready"):
    if time.monotonic() >= deadline: sys.exit(1)
    time.sleep(0.01)"#,
    );
    let second = server("second", "open('ready', 'w').close()");
    let (tools, errors) = connect(&[first, second], tmp.path());
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tools.iter().map(|t| t.spec().name.clone()).collect::<Vec<_>>(), ["first__ticket", "second__ticket"]);
}

#[test]
fn a_server_that_cannot_start_is_named_and_the_others_still_connect() {
    let gone = Server { name: "gone".into(), command: "/no/such/program".into(), ..Server::default() };
    let (tools, errors) = connect(&[gone], Path::new("."));
    assert!(tools.is_empty() && errors[0].starts_with("gone: "), "{errors:?}");
}
