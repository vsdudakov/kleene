//! The engine end to end with a scripted model: the fix flow and the chat flow.

use kleene_flows::budget::Budget;
use kleene_flows::code_index::{CodeIndex, Hit};
use kleene_flows::config::{Config, Endpoint, Limits, Mode};
use kleene_flows::events::{Answer, Event, Status};
use kleene_flows::memory::MemoryDirs;
use kleene_flows::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_flows::{Interrupt, Io, Session};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

struct Scripted {
    replies: Mutex<Vec<Reply>>,
    seen: Arc<Mutex<Vec<(usize, Effort)>>>,
}

impl Model for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn complete(&self, request: &Request<'_>, _: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        self.seen.lock().unwrap().push((request.messages.len(), request.effort));
        on(&Delta::Text("x".into()));
        let mut replies = self.replies.lock().unwrap();
        Ok(if replies.is_empty() {
            Reply { content: "Nothing more.".into(), ..Reply::default() }
        } else {
            replies.remove(0)
        })
    }
}

struct NoIndex;

impl CodeIndex for NoIndex {
    fn symbol(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn usages(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn implementations(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
    fn outline(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn search(&self, _: &str) -> Vec<Hit> {
        Vec::new()
    }
}

#[derive(Default)]
struct Recorder {
    events: Vec<Event>,
    reply: Option<Answer>,
    mode: Mode,
}

impl Io for Recorder {
    fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        self.reply.clone().unwrap_or(Answer::Yes)
    }
    fn mode(&mut self) -> Mode {
        self.mode
    }
}

fn config(root: &Path, check: &str) -> Config {
    let flows = root.join(".kleene/test-flows");
    fs::create_dir_all(&flows).unwrap();
    fs::write(
        flows.join("repair.toml"),
        include_str!("../flows/developer/fix.toml").replace("name = \"fix\"", "name = \"repair\""),
    )
    .unwrap();
    fs::write(flows.join("implement-stage.toml"), include_str!("../flows/developer/implement.toml")).unwrap();
    Config {
        general_agent: false,
        without: Vec::new(),
        root: root.to_path_buf(),
        languages: std::sync::Arc::new(kleene_flows::languages::Registry::default()),
        endpoint: Endpoint { base_url: "http://127.0.0.1:9".into(), model: "scripted".into() },
        effort: Effort::Medium,
        budget: Budget::default(),
        limits: Limits::default(),
        memory: MemoryDirs::for_project(&root.join(".home"), root),
        flow_dirs: vec![flows],
        runs_dir: Some(root.join(".kleene/runs")),
        check: Some(check.into()),
        protect: Vec::new(),
        mode: Mode::Ask,
        split: kleene_flows::config::SplitConfig::default(),
        instructions: Vec::new(),
        sessions_dir: None,
        settings_files: Vec::new(),
        command_dirs: Vec::new(),
        replay_reasoning: false,
        web: false,
        samples: Some(1),
        sandbox: None,
        max_agents: 4,
        reviewer: None,
        scratch_dir: Some(root.join("..").join(format!("{}-samples", root.file_name().unwrap().to_string_lossy()))),
    }
}

fn call(id: &str, name: &str, args: &serde_json::Value) -> ToolCall {
    ToolCall { id: id.into(), name: name.into(), arguments: args.to_string() }
}

type Seen = Arc<Mutex<Vec<(usize, Effort)>>>;

fn session(root: &Path, check: &str, replies: Vec<Reply>) -> (Session, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen: Arc::clone(&seen) });
    (Session::with_parts(config(root, check), model, Arc::new(NoIndex), Vec::new()), seen)
}

#[test]
fn pipeline_repairs_with_a_historical_red_and_current_green_check() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let edit = Reply {
        tool_calls: vec![call("1", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", vec![edit]);
    let result = session.run("repair", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let evidence: Vec<_> = fs::read_dir(tmp.path().join(".kleene/evidence")).unwrap().flatten().collect();
    assert_eq!(evidence.len(), 1);
    let text = fs::read_to_string(evidence[0].path()).unwrap();
    assert!(text.contains("base_run"));
    let journal: kleene_flows::engine::pipeline::Evidence = serde_json::from_str(&text).unwrap();
    let spec = journal
        .state
        .resolve(
            &journal.ports,
            "spec",
            kleene_flows::artifacts::Kind::CheckSpec,
            kleene_flows::artifacts::At::Historical,
        )
        .unwrap();
    let kleene_flows::artifacts::Artifact::CheckSpec(spec) = &spec.value else { panic!("wrong artifact") };
    assert_eq!(journal.state.snapshot(&spec.base).unwrap().files["a.txt"].bytes, b"broken");
}

#[test]
fn pipeline_cannot_weaken_the_test_it_created() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let write = Reply {
        tool_calls: vec![call(
            "1",
            "write",
            &json!({"path":"test_a.py", "content":"from pathlib import Path\nassert Path('a.txt').read_text() == 'fixed'\n"}),
        )],
        ..Reply::default()
    };
    let weaken = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path":"test_a.py","old":"'fixed'","new":"'broken'"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "if test -f test_a.py; then python3 test_a.py; fi", vec![write, weaken]);
    let result = session.run("repair", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert!(fs::read_to_string(tmp.path().join("test_a.py")).unwrap().contains("'fixed'"));
}

#[test]
fn a_green_check_without_reproduction_cannot_finish_a_requested_change() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(tmp.path(), "true", vec![]);
    let result = session.run("repair", "Add a missing feature", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck, "{result:?}");
}

#[test]
fn an_interrupted_check_cannot_publish_success() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(tmp.path(), "sleep 3", vec![]);
    let interrupt = Interrupt::default();
    let cancel = interrupt.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        cancel.raise();
    });
    let result = session.run("repair", "Fix it", &mut Recorder::default(), &interrupt);
    thread.join().unwrap();
    assert_eq!(result.status, Status::Cancelled);
    assert!(!tmp.path().join(".kleene/evidence").exists());
}

#[test]
fn reproduction_and_repair_use_the_same_accepted_test() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let write = Reply {
        tool_calls: vec![call(
            "1",
            "write",
            &json!({"path":"test_a.py", "content":"from pathlib import Path\nassert Path('a.txt').read_text() == 'fixed'\n"}),
        )],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "if test -f test_a.py; then python3 test_a.py; fi", vec![write, repair]);
    let result = session.run("repair", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 2);
}

#[test]
fn a_command_reproduces_without_writing_to_protected_tests() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("tests")).unwrap();
    fs::write(tmp.path().join("tests/original.sh"), "test -f value.txt\n").unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let propose = Reply {
        tool_calls: vec![call(
            "1",
            "propose_check",
            &json!({"program":"sh", "args":["-c", "grep -q fixed value.txt || (echo 'assertion failed: expected fixed'; exit 1)"]}),
        )],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path":"value.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![propose, repair]), seen });
    let mut config = config(tmp.path(), "sh tests/original.sh");
    config.protect = vec!["tests/*".into()];
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("repair", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("tests/original.sh")).unwrap(), "test -f value.txt\n");
    assert_eq!(fs::read_dir(tmp.path().join("tests")).unwrap().count(), 1);
}

#[test]
fn a_proposed_check_cannot_replace_the_original_obligation() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "keep broken").unwrap();
    let propose = Reply {
        tool_calls: vec![call(
            "1",
            "propose_check",
            &json!({"program":"sh", "args":["-c", "grep -q fixed value.txt || (echo 'assertion failed'; exit 1)"]}),
        )],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path":"value.txt","old":"keep broken","new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) =
        session(tmp.path(), "grep -q keep value.txt || (echo 'assertion failed: keep'; exit 1)", vec![propose, repair]);
    let result =
        session.run("repair", "Fix value.txt while retaining keep", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
}

#[test]
fn a_broken_reproducer_is_not_pinned_and_can_be_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call(
                "1",
                "propose_check",
                &json!({"program":"sh", "args":["-c", "echo 'SyntaxError: invalid reproduction'; exit 1"]}),
            )],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call(
                "2",
                "propose_check",
                &json!({"program":"sh", "args":["-c", "grep -q fixed value.txt || (echo 'assertion failed'; exit 1)"]}),
            )],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("3", "edit", &json!({"path":"value.txt","old":"broken","new":"fixed"}))],
            ..Reply::default()
        },
    ];
    let (mut session, _) = session(tmp.path(), "test -f value.txt", replies);
    let result = session.run("repair", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn a_check_that_changes_protected_inputs_is_refused_and_restored() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("original.txt"), "original").unwrap();
    let propose = Reply {
        tool_calls: vec![call(
            "1",
            "propose_check",
            &json!({"program":"sh", "args":["-c", "echo tampered > original.txt; exit 1"]}),
        )],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![propose]), seen });
    let mut config = config(tmp.path(), "true");
    config.protect = vec!["original.txt".into()];
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("repair", "Fix original.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert!(result.reason.unwrap().contains("protected inputs"));
    assert_eq!(fs::read_to_string(tmp.path().join("original.txt")).unwrap(), "original");
}

#[test]
fn checking_protected_python_source_keeps_bytecode_out_of_the_protected_tree() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("shop")).unwrap();
    fs::write(tmp.path().join("shop/__init__.py"), "").unwrap();
    fs::write(tmp.path().join("shop/duration.py"), "ANSWER = 42\n").unwrap();
    let mut cfg = config(tmp.path(), "python3 -c 'import shop.duration; assert shop.duration.ANSWER == 42'");
    cfg.protect = vec!["shop/**".into()];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted { replies: Mutex::new(Vec::new()), seen: Arc::clone(&seen) };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(NoIndex), vec![]);
    let result =
        session.run("repair", kleene_flows::flow::CHECK_ONLY_TASK, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(fs::read_to_string(tmp.path().join("shop/duration.py")).unwrap(), "ANSWER = 42\n");
    assert!(!tmp.path().join("shop/__pycache__").exists());
    assert!(tmp.path().join(".kleene/pycache").is_dir());
}

#[test]
fn a_denied_check_proposal_does_not_execute() {
    struct Deny;
    impl Io for Deny {
        fn emit(&mut self, _: Event) {}
        fn answer(&mut self, _: u64) -> Answer {
            Answer::No { say: None }
        }
        fn mode(&mut self) -> Mode {
            Mode::Ask
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let propose = Reply {
        tool_calls: vec![call(
            "1",
            "propose_check",
            &json!({"program":"sh", "args":["-c", "touch forbidden.txt; exit 1"]}),
        )],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "true", vec![propose]);
    let result = session.run("repair", "Add missing behavior", &mut Deny, &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(!tmp.path().join("forbidden.txt").exists());
}

#[test]
fn regression_check_arguments_preserve_dollars_and_quotes() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let code = "from pathlib import Path; assert Path('value.txt').read_text() == '$1.05'";
    let propose = Reply {
        tool_calls: vec![call("1", "propose_check", &json!({"program":"python3","args":["-c",code]}))],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path":"value.txt","old":"broken","new":"$1.05"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "test -f value.txt", vec![propose, repair]);
    let result = session.run("repair", "Fix the value", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn the_last_allowed_model_call_can_still_be_verified() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let flows = tmp.path().join("flows");
    fs::create_dir(&flows).unwrap();
    let flow = include_str!("../flows/developer/fix.toml");
    fs::write(flows.join("repair.toml"), flow).unwrap();
    let repair = Reply {
        tool_calls: vec![call("1", "edit", &json!({"path":"value.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![repair]), seen });
    let mut config = config(tmp.path(), "grep -q fixed value.txt || (echo 'assertion failed'; exit 1)");
    config.flow_dirs.insert(0, flows);
    config.limits.model_calls = 1;
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("repair", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 1);
}

#[test]
fn reproduction_uses_a_typed_role_and_forces_a_check_after_bounded_exploration() {
    struct Watch {
        inner: Scripted,
        calls: Mutex<usize>,
    }
    impl Model for Watch {
        fn name(&self) -> &'static str {
            "watch"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            interrupt: &Interrupt,
            on: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            if *calls == 4 {
                let tools = request.tools.as_array().unwrap();
                assert_eq!(tools.len(), 1, "{tools:?}");
                assert_eq!(tools[0]["function"]["name"], "propose_check");
                assert!(request.require_tool);
            }
            if *calls == 5 {
                assert!(request.messages.iter().all(|m| m["role"] == "system" || m["role"] == "user"));
                let context =
                    request.messages.iter().map(|m| m["content"].as_str().unwrap_or_default()).collect::<String>();
                assert!(context.contains("accepted regression check"));
                assert!(context.contains("assert Path('value.txt').read_text() == 'fixed'"));
            }
            if *calls == 6 {
                let result =
                    request.messages.iter().rev().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
                assert!(result.contains("broken"), "{result}");
                assert!(!result.contains("exact call before"));
            }
            self.inner.complete(request, interrupt, on)
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    for name in ["value.txt", "a.py", "b.py", "c.py"] {
        fs::write(tmp.path().join(name), "broken").unwrap();
    }
    let mut replies: Vec<_> = ["a.py", "b.py", "c.py"]
        .iter()
        .enumerate()
        .map(|(i, path)| Reply {
            tool_calls: vec![call(&i.to_string(), "read", &json!({"path":path}))],
            ..Reply::default()
        })
        .collect();
    replies.push(Reply {
        tool_calls: vec![call(
            "check",
            "propose_check",
            &json!({"program":"python3", "args":["-c",
            "from pathlib import Path; assert Path('value.txt').read_text() == 'fixed'"]}),
        )],
        ..Reply::default()
    });
    replies.push(Reply { tool_calls: vec![call("read-again", "read", &json!({"path":"a.py"}))], ..Reply::default() });
    replies.push(Reply {
        tool_calls: vec![call("repair", "edit", &json!({"path":"value.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    });
    let flows = tmp.path().join("flows");
    fs::create_dir(&flows).unwrap();
    // Behavior depends on the role, not on a particular prompt filename.
    fs::write(
        flows.join("repair.toml"),
        include_str!("../flows/developer/fix.toml").replace("prompt = \"reproduce.md\"", ""),
    )
    .unwrap();
    let model = Box::new(Watch {
        inner: Scripted { replies: Mutex::new(replies), seen: Arc::new(Mutex::new(Vec::new())) },
        calls: Mutex::new(0),
    });
    let mut cfg = config(tmp.path(), "test -f value.txt");
    cfg.flow_dirs = vec![flows];
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("repair", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 6);
}

#[test]
fn a_node_module_lookup_failure_does_not_pin_a_broken_reproducer() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let bad = Reply {
        tool_calls: vec![call(
            "bad",
            "propose_check",
            &json!({"program":"python3", "args":["-c",
        "import sys; print(\"Error: Cannot find module './dist/wrong'\"); sys.exit(1)"]}),
        )],
        ..Reply::default()
    };
    let good = Reply {
        tool_calls: vec![call(
            "good",
            "propose_check",
            &json!({"program":"python3", "args":["-c",
        "from pathlib import Path; assert Path('value.txt').read_text() == 'fixed'"]}),
        )],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("repair", "edit", &json!({"path":"value.txt", "old":"broken", "new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "test -f value.txt", vec![bad, good, repair]);
    let result = session.run("repair", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 3);
}

#[test]
fn source_probe_runs_through_the_language_adapter_and_original_obligation() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.py"), "def value(): return 1\n").unwrap();
    let probe = Reply {
        tool_calls: vec![call(
            "probe",
            "propose_check",
            &json!({"source":"value.py",
        "code":"from value import value; assert value() == 2"}),
        )],
        ..Reply::default()
    };
    let repair = Reply {
        tool_calls: vec![call("repair", "edit", &json!({"path":"value.py", "old":"return 1", "new":"return 2"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "test -f value.py", vec![probe, repair]);
    let result = session.run("repair", "Fix value()", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn unavailable_environment_requests_input_without_spending_model_calls() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.py"), "x = 1").unwrap();
    let (mut session, _) = session(tmp.path(), "exit 127", vec![]);
    let mut io = Recorder { reply: Some(Answer::Text { text: "Retry the check".into() }), ..Recorder::default() };
    let result = session.run("repair", "Fix a.py", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert_eq!(result.stats.model_calls, 0);
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::PersonAsked { .. })).count(), 2);
    assert_eq!(fs::read_to_string(tmp.path().join("a.py")).unwrap(), "x = 1");
}

#[test]
fn parent_verification_cannot_forget_an_earlier_obligation() {
    use kleene_flows::artifacts::{CheckSpec, snapshot::Snapshot};
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "second").unwrap();
    let snapshot = Snapshot::capture(tmp.path()).unwrap();
    let spec = |text: &str| CheckSpec {
        command: format!("grep -q {text} a.txt"),
        additional: None,
        base: snapshot.id.clone(),
        pins: std::collections::BTreeMap::default(),
        requirement: text.into(),
    };
    let cfg = config(tmp.path(), "true");
    let report =
        kleene_flows::checks::batch::verify(&cfg, &[spec("first"), spec("second")], &Interrupt::default()).unwrap();
    assert!(report.require_success().is_err(), "the last passing check must not hide the first failure");
}

#[test]
fn isolated_units_return_patches_and_never_write_the_parent_workspace() {
    use kleene_flows::artifacts::snapshot::Snapshot;
    use kleene_flows::split::Unit;
    use kleene_flows::workspace::ProjectTree;
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    fs::write(tmp.path().join("b.txt"), "broken").unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    let edit = |path| Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":path,"old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "false", vec![edit("a.txt"), edit("b.txt")]);
    let mut patches = Vec::new();
    for file in ["a.txt", "b.txt"] {
        let unit = Unit {
            baseline: Some(base.id.clone()),
            name: file.into(),
            flow: "repair".into(),
            task: format!("Fix {file}"),
            files: vec![file.into()],
            check: Some(format!("grep -q fixed {file} || (echo 'FAIL {file}'; exit 1)")),
            ..Default::default()
        };
        let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
        assert_eq!(Snapshot::capture(tmp.path()).unwrap().id, base.id);
        patches.push(result.patch.expect("isolated result"));
    }
    let tree = ProjectTree(tmp.path().into());
    for patch in patches {
        patch.apply(&tree).unwrap();
    }
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "fixed");
    assert_eq!(fs::read_to_string(tmp.path().join("b.txt")).unwrap(), "fixed");
}

#[test]
fn a_review_branch_inherits_cancellation_without_claiming_completion() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "unchanged\n").unwrap();
    let mut cfg = config(tmp.path(), "true");
    cfg.check = None;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted { replies: Mutex::new(Vec::new()), seen: Arc::clone(&seen) };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(NoIndex), vec![]);
    let unit = kleene_flows::split::Unit {
        flow: "review".into(),
        task: "Review changes".into(),
        name: "expired review".into(),
        files: vec!["a.txt".into()],
        access: kleene_flows::split::Access::Read,
        ..Default::default()
    };
    let parent = Interrupt::default().with_timeout(std::time::Duration::ZERO);
    let result = session.run_unit(&unit, &mut Recorder::default(), &parent);
    assert_eq!(result.status, Status::Cancelled, "{result:?}");
    assert!(seen.lock().unwrap().is_empty());
    assert!(parent.is_raised());
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "unchanged\n");
}

#[test]
fn an_isolated_unit_rejects_a_changed_baseline_without_calling_the_model() {
    use kleene_flows::artifacts::snapshot::Snapshot;
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "before").unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    fs::write(tmp.path().join("a.txt"), "user edit").unwrap();
    let (mut session, calls) = session(tmp.path(), "true", vec![]);
    let unit = kleene_flows::split::Unit {
        baseline: Some(base.id),
        name: "a".into(),
        flow: "repair".into(),
        task: "Fix a.txt".into(),
        files: vec!["a.txt".into()],
        check: None,
        ..Default::default()
    };
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "user edit");
}

#[test]
fn a_delegated_plan_merges_only_after_children_finish_and_checks_the_combined_tree() {
    use kleene_flows::{Shared, agents::Agents};
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "old").unwrap();
    fs::write(tmp.path().join("b.txt"), "old").unwrap();
    let replies = vec![
        Reply {
            content:
                r#"[{"goal":"Change a.txt to new","files":["a.txt"]},{"goal":"Change b.txt to new","files":["b.txt"]}]"#
                    .into(),
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("a", "edit", &json!({"path":"a.txt","old":"old","new":"new"}))],
            ..Reply::default()
        },
        Reply { content: "Finished a.txt".into(), ..Reply::default() },
        Reply {
            tool_calls: vec![call("b", "edit", &json!({"path":"b.txt","old":"old","new":"new"}))],
            ..Reply::default()
        },
        Reply { content: "Finished b.txt".into(), ..Reply::default() },
    ];
    let cfg = config(tmp.path(), "grep -q new a.txt && grep -q new b.txt");
    let model = Arc::new(Scripted { replies: Mutex::new(replies), seen: Arc::new(Mutex::new(Vec::new())) });
    let shared = Shared::from_parts(&cfg, model, Arc::new(NoIndex));
    let mut agents = Agents::new(cfg, shared);
    let root = agents.start("implement-stage", "Change a.txt and b.txt to new", None);
    let mut children_finished = 0;
    let result = agents
        .wait(
            root,
            &mut |id, event| {
                if id != root && matches!(event, Event::RunFinished { .. }) {
                    children_finished += 1;
                }
            },
            &mut |_| Answer::Yes,
        )
        .unwrap();
    assert_eq!(children_finished, 2);
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(tmp.path().join("b.txt")).unwrap(), "new");
    assert_eq!(result.files_changed.len(), 2);
}

#[test]
fn an_incomplete_child_prevents_publication_of_successful_sibling_changes() {
    struct OneFailure;
    impl Model for OneFailure {
        fn name(&self) -> &'static str {
            "one-failure"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let text = request.messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
            if text.contains("Assigned files: b.txt") {
                return Err(ModelError::Unreachable("branch test failure".into()));
            }
            if text.contains("Assigned files: a.txt") {
                return Ok(if request.messages.iter().any(|m| m["role"] == "tool") {
                    Reply { content: "Updated a.txt".into(), ..Reply::default() }
                } else {
                    Reply {
                        tool_calls: vec![call("a", "edit", &json!({"path":"a.txt","old":"old","new":"new"}))],
                        ..Reply::default()
                    }
                });
            }
            Ok(Reply {
                content: r#"[{"goal":"Update a.txt","files":["a.txt"]},{"goal":"Update b.txt","files":["b.txt"]}]"#
                    .into(),
                ..Reply::default()
            })
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    for path in ["a.txt", "b.txt"] {
        fs::write(tmp.path().join(path), "old").unwrap();
    }
    let cfg = config(tmp.path(), "grep -q new a.txt && grep -q new b.txt");
    let shared = kleene_flows::Shared::from_parts(&cfg, Arc::new(OneFailure), Arc::new(NoIndex));
    let mut agents = kleene_flows::agents::Agents::new(cfg, shared);
    let root = agents.start("implement-stage", "Update both files", None);
    let result = agents.wait(root, &mut |_, _| {}, &mut |_| Answer::Yes).unwrap();
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert!(result.reason.unwrap().contains("branch test failure"));
    for path in ["a.txt", "b.txt"] {
        assert_eq!(fs::read_to_string(tmp.path().join(path)).unwrap(), "old");
    }
}

#[test]
fn isolated_python_edits_do_not_publish_diagnostic_cache_as_source() {
    use kleene_flows::artifacts::snapshot::Snapshot;
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.py"), "def value():\n    return 1\n").unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    let edit = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"value.py","old":"return 1","new":"return 2"}))],
        ..Reply::default()
    };
    let (mut session, _) =
        session(tmp.path(), "true", vec![edit, Reply { content: "Done".into(), ..Reply::default() }]);
    let unit = kleene_flows::split::Unit {
        baseline: Some(base.id),
        name: "value".into(),
        flow: "chat".into(),
        task: "Change value.py to return 2".into(),
        files: vec!["value.py".into()],
        check: None,
        ..Default::default()
    };
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.patch.unwrap().changes.keys().collect::<Vec<_>>(), vec!["value.py"]);
}

#[test]
fn task_catalog_executes_the_bug_template_through_typed_fsm_ports() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let edit = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(
        tmp.path(),
        "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)",
        vec![
            edit,
            Reply { tool_calls: vec![call("review", "report_findings", &json!({"findings":[]}))], ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("fix", "Fix a.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.patch.unwrap().changes.contains_key("a.txt"));
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "implement")));
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count(), 1);
    assert!(tmp.path().join(".kleene/tasks").is_dir());
}

#[test]
fn task_plan_only_describes_the_compiled_template_without_running_checks() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let (mut session, calls) = session(tmp.path(), "touch CHECK_WAS_RUN", vec![]);
    let result = session.run(
        "fix",
        "Fix a.txt",
        &mut Recorder { mode: Mode::Plan, ..Recorder::default() },
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.summary.contains("builtin:task-fix.toml@2"));
    assert!(!tmp.path().join("CHECK_WAS_RUN").exists());
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn an_unregistered_subprocess_adapter_fails_before_any_model_or_check_call() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("settings.json"), r#"{"subprocess_backends":{"implement":"not-installed"}}"#).unwrap();
    let mut cfg = config(tmp.path(), "touch CHECK_WAS_RUN");
    cfg.settings_files = vec![tmp.path().join("settings.json")];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![]), seen: seen.clone() });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let result = session.run("fix", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(result.reason.unwrap().contains("not registered"));
    assert!(seen.lock().unwrap().is_empty());
    assert!(!tmp.path().join("CHECK_WAS_RUN").exists());
}

#[test]
fn task_override_cannot_omit_the_required_verification_stage() {
    use kleene_flows::{artifacts::task::TaskKind, subprocess::catalog};
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let flows = tmp.path().join(".kleene/flows");
    fs::create_dir_all(&flows).unwrap();
    let template =
        catalog::load(TaskKind::Bug, &[]).unwrap().text.replace("process = \"verify\"", "process = \"intake\"");
    fs::write(flows.join("task-fix.toml"), template).unwrap();
    let mut cfg = config(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)");
    cfg.flow_dirs = vec![flows];
    let reply = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let model = Box::new(Scripted {
        replies: Mutex::new(vec![
            reply,
            Reply {
                tool_calls: vec![call("self-review", "report_findings", &json!({"findings":[]}))],
                ..Reply::default()
            },
        ]),
        seen: Arc::new(Mutex::new(vec![])),
    });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let result = session.run("fix", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(result.reason.unwrap().contains("omitted required subprocess verify"));
}

#[test]
fn optional_adapter_wraps_intake_and_verify_without_changing_contracts() {
    use kleene_flows::artifacts::{Bindings, StepResult};
    use kleene_flows::subprocess::{Context, Contract, Error, Subprocess, adapters::Adapter};
    struct Spy(Arc<Mutex<Vec<String>>>);
    struct Wrapped {
        local: Arc<dyn Subprocess>,
        seen: Arc<Mutex<Vec<String>>>,
    }
    impl Adapter for Spy {
        fn bind(&self, local: Arc<dyn Subprocess>) -> Result<Arc<dyn Subprocess>, Error> {
            Ok(Arc::new(Wrapped { local, seen: self.0.clone() }))
        }
    }
    impl Subprocess for Wrapped {
        fn name(&self) -> &str {
            self.local.name()
        }
        fn contract(&self) -> &Contract {
            self.local.contract()
        }
        fn run(&self, ctx: &mut Context<'_>, inputs: &Bindings) -> Result<StepResult, Error> {
            self.seen.lock().unwrap().push(self.name().into());
            self.local.run(ctx, inputs)
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join(".kleene/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"subprocess_backends":{"intake":"spy","verify":"spy"}}"#).unwrap();
    let mut cfg = config(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)");
    cfg.settings_files = vec![settings];
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let reply = Reply {
        tool_calls: vec![call("edit", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let model = Box::new(Scripted { replies: Mutex::new(vec![reply]), seen: Arc::new(Mutex::new(vec![])) });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let seen = Arc::new(Mutex::new(vec![]));
    session.register_subprocess_adapter("spy", Arc::new(Spy(seen.clone()))).unwrap();
    let result = session.run("fix", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(*seen.lock().unwrap(), vec!["intake", "verify"]);
}

fn git_test(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git").args(args).current_dir(root).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim_end_matches('\n').into()
}
#[test]
fn review_includes_new_source_but_excludes_internal_journals_and_generated_files() {
    struct Inspect;
    impl Model for Inspect {
        fn name(&self) -> &'static str {
            "inspect"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let text = serde_json::to_string(request.messages).unwrap();
            assert!(text.contains("new.py"));
            assert!(text.contains("SOURCE_SENTINEL"));
            assert!(!text.contains("GENERATED_SENTINEL"), "review must not read its own logs or caches");
            Ok(Reply { tool_calls: vec![call("r", "report_findings", &json!({"findings":[]}))], ..Reply::default() })
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    git_test(tmp.path(), &["init", "-q"]);
    fs::write(tmp.path().join("new.py"), "SOURCE_SENTINEL = 1\n").unwrap();
    for directory in [".kleene/runs", ".kleene/tasks", ".slm", ".ruff_cache", "node_modules/pkg"] {
        fs::create_dir_all(tmp.path().join(directory)).unwrap();
        fs::write(tmp.path().join(directory).join("record.json"), "GENERATED_SENTINEL\n").unwrap();
    }
    let mut session = Session::with_parts(config(tmp.path(), "true"), Box::new(Inspect), Arc::new(NoIndex), vec![]);
    let result = session.run("self-review", "Review the new source", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn a_self_review_reviews_the_change_made_here_even_when_the_task_names_a_pull_request() {
    // (A task "fix the comments on <PR link>" gives its text to the self-review of kleene's change: the pull
    // request's diff there is the bug kleene has just fixed, found again, and its repair cannot reproduce it.)
    struct Inspect;
    impl Model for Inspect {
        fn name(&self) -> &'static str {
            "inspect"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let text = serde_json::to_string(request.messages).unwrap();
            assert!(text.contains("LOCAL_CHANGE"), "the change made here is reviewed: {text}");
            Ok(Reply { tool_calls: vec![call("r", "report_findings", &json!({"findings":[]}))], ..Reply::default() })
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    git_test(tmp.path(), &["init", "-q"]);
    fs::write(tmp.path().join("app.py"), "x = 1\n").unwrap();
    git_test(tmp.path(), &["add", "."]);
    git_test(
        tmp.path(),
        &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-qm", "start"],
    );
    fs::write(tmp.path().join("app.py"), "x = 1\nLOCAL_CHANGE = 2\n").unwrap();
    let mut io = Recorder::default();
    let mut session = Session::with_parts(config(tmp.path(), "true"), Box::new(Inspect), Arc::new(NoIndex), vec![]);
    let task = "fix the copilot comments on https://github.com/acme/api/pull/15\n\nSelf-review this task change.";
    let result = session.run("self-review", task, &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let titles = format!("{:?}", io.events);
    assert!(!titles.contains("the pull request"), "{titles}");
}

#[test]
fn review_reserves_a_reporting_turn_and_rescues_args_through_normal_validation() {
    struct Inspect {
        calls: Mutex<usize>,
        invalid: bool,
    }
    impl Model for Inspect {
        fn name(&self) -> &'static str {
            "inspect"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let mut count = self.calls.lock().unwrap();
            *count += 1;
            if *count <= 4 {
                return Ok(Reply {
                    tool_calls: vec![call("read", "read", &json!({"path":"a.txt","start":1,"end":1}))],
                    ..Reply::default()
                });
            }
            assert!(request.require_tool);
            let tools = request.tools.as_array().unwrap();
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0]["function"]["name"], "report_findings");
            let findings = if self.invalid {
                json!([{"path":"unseen.txt","line":1,"severity":"bug","message":"Invented finding"}])
            } else {
                json!([{"path":"a.txt","line":1,"severity":"bug","message":"The value is broken"}])
            };
            Ok(Reply {
                content: json!({"name":"report_findings","args":{"findings":findings}}).to_string(),
                ..Reply::default()
            })
        }
    }
    for invalid in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.txt"), "broken\nline 2\nline 3\nline 4\n").unwrap();
        let mut session = Session::with_parts(
            config(tmp.path(), "true"),
            Box::new(Inspect { calls: Mutex::new(0), invalid }),
            Arc::new(NoIndex),
            vec![],
        );
        let mut io = Recorder::default();
        let result = session.run("self-review", "Review a.txt", &mut io, &Interrupt::default());
        if !invalid && result.status != Status::Done {
            for event in &io.events {
                eprintln!("{event:?}");
            }
        }
        if invalid {
            assert_eq!(result.status, Status::Stuck, "{result:?}");
            assert!(result.findings.is_none());
            assert_eq!(result.stats.model_calls, 5);
        } else {
            assert_eq!(result.status, Status::Done, "{result:?}");
            assert_eq!(result.stats.model_calls, 5);
            assert_eq!(result.findings.unwrap().entries.len(), 1);
        }
    }
}

fn tool_reply(id: &str, name: &str, args: &serde_json::Value) -> Reply {
    Reply { tool_calls: vec![call(id, name, args)], ..Reply::default() }
}
fn evidence(step: usize, id: &str, quote: &str) -> serde_json::Value {
    json!({"step":step,"call_id":id,"quote":quote,"interpretation":"Observed evidence for this step"})
}
fn assessment(id: &str, outcome: &str, evidence: &serde_json::Value) -> Reply {
    tool_reply(
        id,
        "assess_result",
        &json!({"outcome":outcome,"conclusion":"Explained from observed evidence", "evidence":evidence,"next":if outcome=="done" {""} else {"Inspect the next planned postcondition"}}),
    )
}

#[test]
fn git_uses_mcp_and_cannot_complete_without_a_post_mutation_read() {
    use kleene_flows::tools::{CallContext, Effect, Outcome, ToolProvider, ToolSpec, ToolView};
    struct Git {
        calls: Arc<Mutex<Vec<String>>>,
        sha: String,
    }
    impl ToolProvider for Git {
        fn specs(&self) -> Vec<ToolSpec> {
            [("git__status", Effect::Observe), ("git__commit", Effect::Execute)]
                .into_iter()
                .map(|(name, effect)| ToolSpec {
                    name: name.into(),
                    label: name.into(),
                    description: "Fixture Git client".into(),
                    parameters: json!({"type":"object"}),
                    effect,
                    subject: None,
                })
                .collect()
        }
        fn call(&mut self, name: &str, _: &serde_json::Value, _: &mut CallContext) -> Option<Outcome> {
            self.calls.lock().unwrap().push(name.into());
            if name == "git__commit" {
                self.sha = "abc123".into();
            }
            Some(Outcome::done(format!("head {}", self.sha), ToolView::Summary(self.sha.clone())))
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let executed = Arc::new(Mutex::new(Vec::new()));
    let replies = vec![
        tool_reply(
            "plan",
            "plan_work",
            &json!({"question":"Commit requested changes", "steps":["inspect", "commit", "verify"]}),
        ),
        tool_reply("before", "git__status", &json!({})),
        assessment("assess1", "continue", &json!([evidence(0, "before", "old")])),
        tool_reply("commit", "git__commit", &json!({})),
        // Claiming completion from the mutation receipt must fail, keeping the FSM in assess.
        assessment("premature", "done", &json!([evidence(1, "commit", "abc123"), evidence(2, "commit", "abc123")])),
        assessment("assess2", "continue", &json!([evidence(1, "commit", "abc123")])),
        tool_reply("after", "git__status", &json!({})),
        assessment("final", "done", &json!([evidence(2, "after", "abc123")])),
    ];
    let model = Scripted { replies: Mutex::new(replies), seen: Arc::new(Mutex::new(vec![])) };
    let mut session = Session::with_parts(
        config(tmp.path(), "false"),
        Box::new(model),
        Arc::new(NoIndex),
        vec![Box::new(Git { calls: executed.clone(), sha: "old".into() })],
    );
    let mut io = Recorder::default();
    let result = session.run("git", "Commit the requested changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(*executed.lock().unwrap(), ["git__status", "git__commit", "git__status"]);
    assert!(io.events.iter().any(|e| matches!(e, Event::ToolFinished { ok: false, .. })));
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title.starts_with("Shell"))));
}

#[test]
fn spike_reads_and_probes_in_one_loop_and_answers_without_publishing_edits() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let replies = vec![
        tool_reply("source", "read", &json!({"path":"value.txt"})),
        tool_reply(
            "probe",
            "experiment",
            &json!({"program":"python3","args":["-c","from pathlib import Path; Path('value.txt').write_text('1'); assert False"]}),
        ),
        Reply { content: "value.txt:1 holds 0 where 1 is expected.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), "false", replies);
    let mut io = Recorder::default();
    let result = session.run("spike", "The value should be 1", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 3);
    assert!(result.answer.contains("value.txt:1"));
    // The probe ran, in its own copy: a read-only step does not refuse it, and nothing is published.
    assert!(
        io.events
            .iter()
            .any(|e| matches!(e, Event::ToolFinished { ok: true, title, .. } if title.starts_with("Experiment")))
    );
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
    assert!(result.files_changed.is_empty());
}

#[test]
fn a_spike_refuses_an_edit_and_a_command_that_writes() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let replies = vec![
        tool_reply("write", "shell", &json!({"command":"echo 1 > value.txt"})),
        Reply { content: "value.txt:1 holds 0.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), "false", replies);
    let result = session.run("spike", "The value should be 1", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "0");
}

#[test]
fn a_feature_s_repair_cycle_carries_the_latest_receipt_and_every_check() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let replies = vec![
        Reply { content: r#"[{"goal":"Set the value","files":["value.txt"]}]"#.into(), ..Reply::default() },
        tool_reply("initial", "edit", &json!({"path":"value.txt","old":"0","new":"1"})),
        Reply { content: "Set the value.".into(), ..Reply::default() },
        tool_reply(
            "finding",
            "report_findings",
            &json!({"findings":[{"path":"value.txt","line":1,"severity":"bug","message":"The required value is 2, not 1"}]}),
        ),
        tool_reply(
            "red",
            "propose_check",
            &json!({"program":"python3","args":["-c","from pathlib import Path; assert Path('value.txt').read_text() == '2'"]}),
        ),
        tool_reply("repair", "edit", &json!({"path":"value.txt","old":"1","new":"2"})),
        tool_reply("clean", "report_findings", &json!({"findings":[]})),
    ];
    let (mut session, _) =
        session(tmp.path(), "grep -Eq '^[12]$' value.txt || (echo 'FAIL value.txt'; exit 1)", replies);
    let mut io = Recorder::default();
    let result = session.run("implement", "Set value.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "2");
    assert!(result.checks.iter().any(|c| c.additional.is_some()));
    assert!(result.findings.unwrap().entries.is_empty());
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state=="repair-finding")));
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count(), 1);
}

#[test]
fn a_repair_that_fails_after_self_review_stops_with_the_verified_change_and_its_findings() {
    // (The change asked for passed its checks; the self-review then raised something the repair could not
    // reproduce. That was a stuck task with nothing kept: a PR's comments fixed and checked, never pushed.)
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let replies = vec![
        Reply { content: r#"[{"goal":"Set the value","files":["value.txt"]}]"#.into(), ..Reply::default() },
        tool_reply("initial", "edit", &json!({"path":"value.txt","old":"0","new":"1"})),
        Reply { content: "Set the value.".into(), ..Reply::default() },
        tool_reply(
            "finding",
            "report_findings",
            &json!({"findings":[{"path":"value.txt","line":1,"severity":"bug","message":"A value past 2^63 overflows"}]}),
        ),
        // (The repair edits, then has nothing more to say: it never reproduces the finding.)
        tool_reply("repair", "edit", &json!({"path":"value.txt","old":"1","new":"9"})),
    ];
    let (mut session, _) =
        session(tmp.path(), "grep -Eq '^[19]$' value.txt || (echo 'FAIL value.txt'; exit 1)", replies);
    let mut io = Recorder::default();
    let result = session.run("implement", "Set value.txt", &mut io, &Interrupt::default());
    // (Checks passing is not the request done: the workflow stops, for kleene's own reason, with the change
    // back as it passed its checks and the finding kept, for the general agent to carry on from.)
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.txt")).unwrap(), "1", "the verified change is back");
    assert_eq!(result.files_changed, ["value.txt"]);
    let findings = format!("{:?}", result.findings);
    assert!(findings.contains("A value past 2^63 overflows"), "{findings}");
    assert_eq!(result.stop, Some(kleene_flows::StopKind::Internal));
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state=="repair-finding")));
}

#[test]
fn maintenance_selects_its_own_check_and_does_not_repair_unrelated_failures() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("ru.txt"), "Save\n").unwrap();
    fs::write(tmp.path().join("auth.test"), "PREEXISTING AUTH FAILURE\n").unwrap();
    let targeted = "grep -q 'Сохранить' ru.txt";
    let replies = vec![
        Reply { content: json!({"files":["ru.txt"],"acceptance":["Save is translated to Russian"],"check":targeted,"approach":"change","reason":"Checks the UI label; authentication is unrelated"}).to_string(), ..Reply::default() },
        Reply { content: r#"[{"goal":"Translate label","files":["ru.txt"]}]"#.into(), ..Reply::default() },
        Reply { tool_calls: vec![call("edit", "edit", &json!({"path":"ru.txt","old":"Save","new":"Сохранить"}))], ..Reply::default() },
        Reply { content: "Translated the label.".into(), ..Reply::default() },
        Reply { tool_calls: vec![call("review", "report_findings", &json!({"findings":[]}))], ..Reply::default() },
    ];
    let mut cfg = config(tmp.path(), "unused");
    cfg.check = None;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted { replies: Mutex::new(replies), seen: Arc::clone(&seen) };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(NoIndex), vec![]);
    let mut io = Recorder::default();
    let result = session.run(
        "fix",
        "Review all UI strings without Russian translation and fix them",
        &mut io,
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("auth.test")).unwrap(), "PREEXISTING AUTH FAILURE\n");
    assert_eq!(result.files_changed, ["ru.txt"]);
    assert!(result.checks.iter().all(|c| c.command == targeted));
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "task-scope / plan")));
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title.contains("cargo test"))));
}

/// The replies in turn, except acceptance's review of the open finding, told by its request.
struct Again {
    then: Scripted,
    findings: serde_json::Value,
    asked: Mutex<usize>,
}
impl Model for Again {
    fn name(&self) -> &'static str {
        "again"
    }
    fn complete(&self, r: &Request<'_>, i: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        let text = serde_json::to_string(r.messages).unwrap();
        if text.contains("An earlier review found these") && r.tools.to_string().contains("report_findings") {
            *self.asked.lock().unwrap() += 1;
            // (A finding is reported from code shown: the file is read first.)
            if !text.contains("\"role\":\"tool\"") && r.tools.to_string().contains("\"read\"") {
                return Ok(tool_reply("look", "read", &json!({"path": "value.txt"})));
            }
            return Ok(tool_reply("again", "report_findings", &json!({ "findings": self.findings })));
        }
        self.then.complete(r, i, on)
    }
}

/// The self-review left a finding its repair could not reproduce; the general agent carries the request on, and
/// acceptance reviews the finding again on the final files (ADR 0010; what stage 4 of ADR 0012 must keep).
fn carried_with_a_finding_left_open(again: serde_json::Value) -> kleene_flows::RunResult {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "0").unwrap();
    let replies = vec![
        Reply { content: r#"[{"goal":"Set the value","files":["value.txt"]}]"#.into(), ..Reply::default() },
        tool_reply("initial", "edit", &json!({"path":"value.txt","old":"0","new":"1"})),
        Reply { content: "Set the value.".into(), ..Reply::default() },
        tool_reply(
            "finding",
            "report_findings",
            &json!({"findings":[{"path":"value.txt","line":1,"severity":"bug","message":"A value past 2^63 overflows"}]}),
        ),
        tool_reply("repair", "edit", &json!({"path":"value.txt","old":"1","new":"9"})),
    ];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Again {
        then: Scripted { replies: Mutex::new(replies), seen },
        findings: again,
        asked: Mutex::new(0),
    });
    let config = Config {
        general_agent: true,
        without: Vec::new(),
        ..config(tmp.path(), "grep -Eq '^[19]$' value.txt || (echo 'FAIL value.txt'; exit 1)")
    };
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let mut io = Recorder::default();
    let result = session.run("implement", "Set value.txt", &mut io, &Interrupt::default());
    if std::env::var("DEBUG_EVENTS").is_ok() {
        for e in &io.events {
            eprintln!("{e:?}");
        }
    }
    result
}

#[test]
fn a_finding_left_open_is_reviewed_again_on_the_final_files_and_done_when_it_no_longer_holds() {
    let result = carried_with_a_finding_left_open(json!([]));
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.findings.as_ref().is_none_or(|f| f.entries.is_empty()), "{:?}", result.findings);
}

#[test]
fn a_finding_that_still_holds_on_the_final_files_is_not_done() {
    let still = json!([{"path":"value.txt","line":1,"severity":"bug","message":"A value past 2^63 overflows"}]);
    let result = carried_with_a_finding_left_open(still);
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    let reason = result.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("still hold") && reason.contains("2^63 overflows"), "{result:?}");
}
