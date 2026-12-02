//! The engine end to end with a scripted model: the fix flow and the chat flow.

use kleene_core::budget::Budget;
use kleene_core::code_index::{CodeIndex, Hit};
use kleene_core::config::{Config, Endpoint, Limits, Mode};
use kleene_core::events::{Answer, Event, Status};
use kleene_core::memory::MemoryDirs;
use kleene_core::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_core::{Interrupt, Io, Session};
use serde_json::json;
use std::fmt::Write as _;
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
}

impl Io for Recorder {
    fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        self.reply.clone().unwrap_or(Answer::Yes)
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
}

fn config(root: &Path, check: &str) -> Config {
    Config {
        root: root.to_path_buf(),
        languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
        endpoint: Endpoint { base_url: "http://127.0.0.1:9".into(), model: "scripted".into() },
        effort: Effort::Medium,
        budget: Budget::default(),
        limits: Limits::default(),
        memory: MemoryDirs::for_project(&root.join(".home"), root),
        flow_dirs: Vec::new(),
        runs_dir: Some(root.join(".kleene/runs")),
        check: Some(check.into()),
        protect: Vec::new(),
        mode: Mode::Ask,
        split: kleene_core::config::SplitConfig::default(),
        instructions: Vec::new(),
        sessions_dir: None,
        settings_files: Vec::new(),
        command_dirs: Vec::new(),
        replay_reasoning: false,
        web: false,
        samples: Some(1),
        sandbox: None,
        max_agents: 4,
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
    let result = session.run("fix-pipeline", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let evidence: Vec<_> = fs::read_dir(tmp.path().join(".kleene/evidence")).unwrap().flatten().collect();
    assert_eq!(evidence.len(), 1);
    let text = fs::read_to_string(evidence[0].path()).unwrap();
    assert!(text.contains("base_run"));
    let journal: kleene_core::engine::pipeline::Evidence = serde_json::from_str(&text).unwrap();
    let spec = journal
        .state
        .resolve(
            &journal.ports,
            "spec",
            kleene_core::artifacts::Kind::CheckSpec,
            kleene_core::artifacts::At::Historical,
        )
        .unwrap();
    let kleene_core::artifacts::Artifact::CheckSpec(spec) = &spec.value else { panic!("wrong artifact") };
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
    let result = session.run("fix-pipeline", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done, "{result:?}");
    assert!(fs::read_to_string(tmp.path().join("test_a.py")).unwrap().contains("'fixed'"));
}

#[test]
fn a_green_check_without_reproduction_cannot_finish_a_requested_change() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(tmp.path(), "true", vec![]);
    let result = session.run("fix-pipeline", "Add a missing feature", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix it", &mut Recorder::default(), &interrupt);
    thread.join().unwrap();
    assert_eq!(result.status, Status::Cancelled);
    assert!(!tmp.path().join(".kleene/evidence").exists());
}

#[test]
fn an_audit_that_exhausted_its_budget_reports_partial_not_done() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.py"), "print('message')\n").unwrap();
    let plan = Reply {
        content: "Search: matches print\nGlobs: *.py\nJudge: is this a print call?".into(),
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![plan]), seen });
    let mut config = config(tmp.path(), "true");
    config.limits.audit_calls = 0;
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("audit", "Find all print calls", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert!(result.answer.contains("Partial audit"), "{result:?}");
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
    let result = session.run("fix-pipeline", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run(
        "fix-pipeline",
        "Fix value.txt while retaining keep",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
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
    let result = session.run("fix-pipeline", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix original.txt", &mut Recorder::default(), &Interrupt::default());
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
        session.run("fix", kleene_core::flow::CHECK_ONLY_TASK, &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Add missing behavior", &mut Deny, &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix the value", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn the_last_allowed_model_call_can_still_be_verified() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.txt"), "broken").unwrap();
    let flows = tmp.path().join("flows");
    fs::create_dir(&flows).unwrap();
    let flow = include_str!("../flows/fix-pipeline.toml")
        .replace("max_calls = 16", "max_calls = 1")
        .replace("max_no_progress = 8", "max_no_progress = 1");
    fs::write(flows.join("fix-pipeline.toml"), flow).unwrap();
    let repair = Reply {
        tool_calls: vec![call("1", "edit", &json!({"path":"value.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![repair]), seen });
    let mut config = config(tmp.path(), "grep -q fixed value.txt || (echo 'assertion failed'; exit 1)");
    config.flow_dirs = vec![flows];
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("fix-pipeline", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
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
        flows.join("fix-pipeline.toml"),
        include_str!("../flows/fix-pipeline.toml").replace("prompt = \"reproduce-pipeline.md\"", ""),
    )
    .unwrap();
    let model = Box::new(Watch {
        inner: Scripted { replies: Mutex::new(replies), seen: Arc::new(Mutex::new(Vec::new())) },
        calls: Mutex::new(0),
    });
    let mut cfg = config(tmp.path(), "test -f value.txt");
    cfg.flow_dirs = vec![flows];
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("fix-pipeline", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix value.txt", &mut Recorder::default(), &Interrupt::default());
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
    let result = session.run("fix-pipeline", "Fix value()", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn unavailable_environment_requests_input_without_spending_model_calls() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.py"), "x = 1").unwrap();
    let (mut session, _) = session(tmp.path(), "exit 127", vec![]);
    let mut io = Recorder { reply: Some(Answer::Text { text: "Retry the check".into() }), ..Recorder::default() };
    let result = session.run("fix-pipeline", "Fix a.py", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert_eq!(result.stats.model_calls, 0);
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::PersonAsked { .. })).count(), 2);
    assert_eq!(fs::read_to_string(tmp.path().join("a.py")).unwrap(), "x = 1");
}

struct ReorderIndex;
impl CodeIndex for ReorderIndex {
    fn symbol(&self, name: &str) -> Vec<Hit> {
        if name == "reorder" {
            vec![Hit {
                path: "value.py".into(),
                line: 1,
                kind: Some("function".into()),
                text: "def reorder(level, minimum):".into(),
            }]
        } else {
            Vec::new()
        }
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
fn write_tests(root: &Path, assertion: &str, check: &str) -> (Session, String) {
    let original = "def reorder(level, minimum):\n    return level <= minimum\n".to_string();
    fs::write(root.join("value.py"), &original).unwrap();
    fs::write(root.join("test_existing.py"),
        "import unittest\nfrom value import reorder\n\nclass Existing(unittest.TestCase):\n    def test_ordinary(self):\n        self.assertTrue(reorder(2, 3))\n").unwrap();
    let content = format!(
        "import unittest\nfrom value import reorder\n\nclass ReorderTests(unittest.TestCase):\n    def test_boundary(self):\n        {assertion}\n"
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted {
        replies: Mutex::new(vec![Reply {
            tool_calls: vec![call("write", "write", &json!({"path":"test_reorder.py","content":content}))],
            ..Reply::default()
        }]),
        seen,
    };
    let mut cfg = config(root, check);
    cfg.protect = vec!["value.py".into()];
    (Session::with_parts(cfg, Box::new(model), Arc::new(ReorderIndex), Vec::new()), original)
}

#[test]
fn test_write_accepts_only_tests_that_pass_original_and_kill_a_mutant() {
    let tmp = tempfile::tempdir().unwrap();
    let check = "python3 -B -m unittest discover -s . -p 'test_*.py'";
    let (mut session, original) = write_tests(tmp.path(), "self.assertTrue(reorder(3, 3))", check);
    let result = session.run(
        "test-write",
        "Write tests for reorder() in value.py.",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.files_changed, ["test_reorder.py"]);
    assert_eq!(fs::read_to_string(tmp.path().join("value.py")).unwrap(), original);
}

#[test]
fn test_write_does_not_accept_surviving_mutants() {
    let tmp = tempfile::tempdir().unwrap();
    let check = "python3 -B -m unittest discover -s . -p 'test_*.py'";
    let (mut session, original) = write_tests(tmp.path(), "self.assertTrue(True)", check);
    let result = session.run(
        "test-write",
        "Write tests for reorder() in value.py.",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("value.py")).unwrap(), original);
}

#[test]
fn a_crashed_mutation_check_is_inconclusive_not_a_killed_mutant() {
    let tmp = tempfile::tempdir().unwrap();
    let check = "python3 -B -c \"from pathlib import Path; import sys; sys.exit(2 if 'level < minimum' in Path('value.py').read_text() else 0)\"";
    let (mut session, original) = write_tests(tmp.path(), "self.assertTrue(reorder(3, 3))", check);
    let result = session.run(
        "test-write",
        "Write tests for reorder() in value.py.",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert_eq!(result.stats.model_calls, 1);
    assert_eq!(fs::read_to_string(tmp.path().join("value.py")).unwrap(), original);
}

#[test]
fn review_repair_rechecks_obligations_and_emits_only_one_parent_completion() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let reply = |name, args| Reply { tool_calls: vec![call("1", name, &args)], ..Reply::default() };
    let replies = vec![
        reply("read", json!({"path":"a.txt"})),
        reply(
            "report_findings",
            json!({"findings":[{"path":"a.txt","line":1,"severity":"bug","message":"Use fixed instead of broken"}]}),
        ),
        reply("edit", json!({"path":"a.txt","old":"broken","new":"fixed"})),
        reply("report_findings", json!({"findings":[]})),
    ];
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", replies);
    let mut io = Recorder::default();
    let result = session.run("review-fix", "Review and repair a.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 4);
    assert_eq!(result.checks.len(), 2);
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::RunFinished { .. })).count(), 1);
    assert!(result.findings.unwrap().entries.is_empty());
}

#[test]
fn parent_verification_cannot_forget_an_earlier_obligation() {
    use kleene_core::artifacts::{CheckSpec, snapshot::Snapshot};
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
        kleene_core::checks::batch::verify(&cfg, &[spec("first"), spec("second")], &Interrupt::default()).unwrap();
    assert!(report.require_success().is_err(), "the last passing check must not hide the first failure");
}

#[test]
fn isolated_units_return_patches_and_never_write_the_parent_workspace() {
    use kleene_core::artifacts::snapshot::Snapshot;
    use kleene_core::split::Unit;
    use kleene_core::workspace::ProjectTree;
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
            flow: "fix-pipeline".into(),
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
fn review_unit_keeps_original_diff_in_a_copy_without_git_history() {
    struct ReviewInput(u32, Effort);
    impl Model for ReviewInput {
        fn name(&self) -> &'static str {
            "review-input"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            interrupt: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            assert!(interrupt.remaining().unwrap() > std::time::Duration::from_secs(3500));
            let input = request.messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
            assert!(input.contains("-old") && input.contains("+new"), "original diff must survive: {input}");
            assert!(!input.contains("+unrelated legacy source"), "scratch Git must not invent additions");
            assert!(input.contains("1 | unrelated legacy source"), "shared source context must be supplied");
            if request.tools.as_array().is_some_and(|v| !v.is_empty()) {
                Ok(Reply {
                    tool_calls: vec![call("r", "review_report", &json!({"findings":[],"needs":[]}))],
                    ..Reply::default()
                })
            } else {
                assert_eq!(request.max_tokens, self.0);
                assert_eq!(request.effort, self.1);
                Ok(Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() })
            }
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "new\n").unwrap();
    fs::write(tmp.path().join("b.txt"), "unrelated legacy source\n").unwrap();
    let base = kleene_core::artifacts::snapshot::Snapshot::capture(tmp.path()).unwrap();
    let input = kleene_core::project::diff::parse(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n",
    );
    let mut cfg = config(tmp.path(), "true");
    cfg.check = None;
    let mut session =
        Session::with_parts(cfg.clone(), Box::new(ReviewInput(4096, Effort::Max)), Arc::new(NoIndex), vec![]);
    let unit = kleene_core::split::Unit {
        name: "review input".into(),
        flow: "review".into(),
        task: "Review changes".into(),
        files: vec!["a.txt".into()],
        access: kleene_core::split::Access::Read,
        baseline: Some(base.id.clone()),
        review_input: Some(input),
        review_context: kleene_core::project::diff::parse(
            "diff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-old contract\n+unrelated legacy source\n",
        ),
        analysis_tokens: Some(4096),
        ..Default::default()
    };
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.patch.unwrap().changes.is_empty());
    // Ordinary review branches inherit the full flow allowance, even when
    // their scratch copy has no Git history. Explicit per-unit caps still work.
    let unit = kleene_core::split::Unit { analysis_tokens: None, analysis_effort: Some(Effort::Medium), ..unit };
    let mut session = Session::with_parts(cfg, Box::new(ReviewInput(32768, Effort::Medium)), Arc::new(NoIndex), vec![]);
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.patch.unwrap().changes.is_empty());
    assert_eq!(kleene_core::artifacts::snapshot::Snapshot::capture(tmp.path()).unwrap().id, base.id);
}

#[test]
fn an_expired_review_branch_reports_its_time_allowance_without_claiming_completion() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "unchanged\n").unwrap();
    let mut cfg = config(tmp.path(), "true");
    cfg.check = None;
    cfg.limits.review_branch_timeout = std::time::Duration::ZERO;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted { replies: Mutex::new(Vec::new()), seen: Arc::clone(&seen) };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(NoIndex), vec![]);
    let unit = kleene_core::split::Unit {
        flow: "review".into(),
        task: "Review changes".into(),
        name: "expired review".into(),
        files: vec!["a.txt".into()],
        access: kleene_core::split::Access::Read,
        ..Default::default()
    };
    let parent = Interrupt::default();
    let result = session.run_unit(&unit, &mut Recorder::default(), &parent);
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert!(result.reason.unwrap().contains("0-second time allowance"));
    assert!(seen.lock().unwrap().is_empty());
    assert!(!parent.is_raised());
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "unchanged\n");
}

#[test]
fn an_isolated_unit_rejects_a_changed_baseline_without_calling_the_model() {
    use kleene_core::artifacts::snapshot::Snapshot;
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "before").unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    fs::write(tmp.path().join("a.txt"), "user edit").unwrap();
    let (mut session, calls) = session(tmp.path(), "true", vec![]);
    let unit = kleene_core::split::Unit {
        baseline: Some(base.id),
        name: "a".into(),
        flow: "fix-pipeline".into(),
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
    use kleene_core::{Shared, agents::Agents};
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
    let root = agents.start("work", "Change a.txt and b.txt to new", None);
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
    let shared = kleene_core::Shared::from_parts(&cfg, Arc::new(OneFailure), Arc::new(NoIndex));
    let mut agents = kleene_core::agents::Agents::new(cfg, shared);
    let root = agents.start("work", "Update both files", None);
    let result = agents.wait(root, &mut |_, _| {}, &mut |_| Answer::Yes).unwrap();
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert!(result.reason.unwrap().contains("branch test failure"));
    for path in ["a.txt", "b.txt"] {
        assert_eq!(fs::read_to_string(tmp.path().join(path)).unwrap(), "old");
    }
}

#[test]
fn isolated_python_edits_do_not_publish_diagnostic_cache_as_source() {
    use kleene_core::artifacts::snapshot::Snapshot;
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("value.py"), "def value():\n    return 1\n").unwrap();
    let base = Snapshot::capture(tmp.path()).unwrap();
    let edit = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"value.py","old":"return 1","new":"return 2"}))],
        ..Reply::default()
    };
    let (mut session, _) =
        session(tmp.path(), "true", vec![edit, Reply { content: "Done".into(), ..Reply::default() }]);
    let unit = kleene_core::split::Unit {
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
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", vec![edit]);
    let mut io = Recorder::default();
    let result = session.run("task", "Fix a.txt", &mut io, &Interrupt::default());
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
    let result = session.run("task-plan", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.summary.contains("builtin:task-bug.toml@1"));
    assert!(!tmp.path().join("CHECK_WAS_RUN").exists());
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn an_unregistered_subprocess_adapter_fails_before_any_model_or_check_call() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("settings.json"), r#"{"subprocess_backends":{"plan":"not-installed"}}"#).unwrap();
    let mut cfg = config(tmp.path(), "touch CHECK_WAS_RUN");
    cfg.settings_files = vec![tmp.path().join("settings.json")];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![]), seen: seen.clone() });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let result = session.run("task", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(result.reason.unwrap().contains("not registered"));
    assert!(seen.lock().unwrap().is_empty());
    assert!(!tmp.path().join("CHECK_WAS_RUN").exists());
}

#[test]
fn task_requires_a_separate_answer_to_every_unresolved_decision() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call(
                "p",
                "plan_task",
                &json!({"kind":"bug","files":["a.txt"],"docs_required":false,
            "uncertainties":["Which behavior?", "Which compatibility target?"]}),
            )],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
            ..Reply::default()
        },
    ];
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", replies);
    let mut io =
        Recorder { reply: Some(Answer::Text { text: "Use the documented behavior".into() }), ..Recorder::default() };
    let result = session.run("task", "Resolve the behavior of a.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::PersonAsked { .. })).count(), 2);
}

#[test]
fn task_override_cannot_omit_the_required_verification_stage() {
    use kleene_core::{artifacts::task::TaskKind, subprocess::catalog};
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let flows = tmp.path().join(".kleene/flows");
    fs::create_dir_all(&flows).unwrap();
    let template =
        catalog::load(TaskKind::Bug, &[]).unwrap().text.replace("process = \"verify\"", "process = \"intake\"");
    fs::write(flows.join("task-bug.toml"), template).unwrap();
    let mut cfg = config(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)");
    cfg.flow_dirs = vec![flows];
    let reply = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    };
    let model = Box::new(Scripted { replies: Mutex::new(vec![reply]), seen: Arc::new(Mutex::new(vec![])) });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let result = session.run("task", "Fix a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(result.reason.unwrap().contains("omitted required subprocess verify"));
}

#[test]
fn task_bulk_replaces_all_cited_occurrences_and_verifies_the_combined_result() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "old old\n").unwrap();
    fs::write(tmp.path().join("b.txt"), "old\n").unwrap();
    let replies =
        vec![Reply { tool_calls: vec![call("r", "report_findings", &json!({"findings":[]}))], ..Reply::default() }];
    let (mut session, _) = session(tmp.path(), "grep -q 'new new' a.txt && grep -q new b.txt", replies);
    let result = session.run(
        "task",
        "Replace 'old' with 'new' in a.txt and b.txt",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "new new\n");
    assert_eq!(fs::read_to_string(tmp.path().join("b.txt")).unwrap(), "new\n");
    assert!(result.findings.unwrap().entries.is_empty());
}

#[test]
fn task_bulk_does_not_publish_when_permission_is_denied() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "old\n").unwrap();
    let (mut session, calls) = session(tmp.path(), "true", vec![]);
    let mut io = Recorder { reply: Some(Answer::No { say: None }), ..Recorder::default() };
    let result = session.run("task", "Replace 'old' with 'new' in a.txt", &mut io, &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "old\n");
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn optional_adapter_can_wrap_both_planning_and_review_without_changing_the_default() {
    use kleene_core::artifacts::{Bindings, StepResult};
    use kleene_core::subprocess::{Context, Contract, Error, Subprocess, adapters::Adapter};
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
    fs::write(&settings, r#"{"subprocess_backends":{"plan":"spy","review":"spy"}}"#).unwrap();
    let mut cfg = config(tmp.path(), "false");
    cfg.settings_files = vec![settings];
    let reply = Reply { tool_calls: vec![call("r", "report_findings", &json!({"findings":[]}))], ..Reply::default() };
    let model = Box::new(Scripted { replies: Mutex::new(vec![reply]), seen: Arc::new(Mutex::new(vec![])) });
    let mut session = Session::with_parts(cfg, model, Arc::new(NoIndex), vec![]);
    let seen = Arc::new(Mutex::new(vec![]));
    session.register_subprocess_adapter("spy", Arc::new(Spy(seen.clone()))).unwrap();
    let result = session.run("task", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(*seen.lock().unwrap(), vec!["plan", "review"]);
}

#[test]
fn invalid_planner_output_is_not_executed_but_its_usage_is_counted() {
    let tmp = tempfile::tempdir().unwrap();
    let reply = Reply {
        content: "unstructured plan".into(),
        usage: Some(kleene_core::model::Usage { prompt: 123, completion: 45, cached: None }),
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "touch CHECK_WAS_RUN", vec![reply]);
    let result = session.run("task", "Do something useful", &mut Recorder::default(), &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert_eq!(result.stats.model_calls, 2);
    assert_eq!(result.stats.tokens_sent, 123);
    assert_eq!(result.stats.tokens_received, 45);
    assert!(!tmp.path().join("CHECK_WAS_RUN").exists());
}

#[test]
fn docs_flow_rejects_build_code_and_allows_readme_edits() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("CMakeLists.txt"), "old").unwrap();
    fs::write(tmp.path().join("README"), "old").unwrap();
    let edit = |path| Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":path,"old":"old","new":"new"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "true", vec![edit("CMakeLists.txt"), edit("README")]);
    let result = session.run("docs", "Update documentation", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("CMakeLists.txt")).unwrap(), "old");
    assert_eq!(fs::read_to_string(tmp.path().join("README")).unwrap(), "new");
}

fn repository(root: &Path) {
    git_test(root, &["init", "-q"]);
    git_test(root, &["config", "user.name", "Test"]);
    git_test(root, &["config", "user.email", "test@example.invalid"]);
    git_test(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("a.txt"), "old\n").unwrap();
    fs::write(root.join("b.txt"), "base\n").unwrap();
    fs::write(root.join("c.txt"), "base\n").unwrap();
    fs::write(root.join(".gitignore"), ".kleene/\n.home/\n").unwrap();
    git_test(root, &["add", "a.txt", "b.txt", "c.txt", ".gitignore"]);
    git_test(root, &["commit", "-qm", "base"]);
}
fn git_test(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git").args(args).current_dir(root).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim_end_matches('\n').into()
}
fn commit_inputs(root: &Path) -> (kleene_core::workspace::Patch, Vec<kleene_core::artifacts::CheckSpec>) {
    use kleene_core::artifacts::{CheckSpec, snapshot::Snapshot};
    let before = Snapshot::capture(root).unwrap();
    fs::write(root.join("a.txt"), "new\n").unwrap();
    let after = Snapshot::capture(root).unwrap();
    let spec = CheckSpec {
        command: "grep -q new a.txt".into(),
        additional: None,
        pins: std::collections::BTreeMap::default(),
        base: before.id.clone(),
        requirement: "change a".into(),
    };
    (kleene_core::workspace::Patch::between(&before, &after), vec![spec])
}
#[test]
fn task_commit_preserves_unrelated_staged_and_unstaged_changes() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    fs::write(tmp.path().join("b.txt"), "staged\n").unwrap();
    git_test(tmp.path(), &["add", "b.txt"]);
    fs::write(tmp.path().join("c.txt"), "unstaged\n").unwrap();
    let (patch, checks) = commit_inputs(tmp.path());
    let config = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let service = kleene_core::commit::Committer::new(&config, &interrupt);
    let intent = service.commit("owned", "Change a", &patch, &checks).unwrap();
    assert!(intent.complete);
    assert_eq!(git_test(tmp.path(), &["show", "HEAD:a.txt"]), "new");
    assert_eq!(git_test(tmp.path(), &["show", "HEAD:b.txt"]), "base");
    assert_eq!(git_test(tmp.path(), &["diff", "--cached", "--name-only"]), "b.txt");
    assert_eq!(git_test(tmp.path(), &["diff", "--name-only"]), "c.txt");
    let again = service.commit("owned", "Change a", &patch, &checks).unwrap();
    assert_eq!(again.commit, intent.commit);
    assert_eq!(git_test(tmp.path(), &["rev-list", "--count", "HEAD"]), "2");
}
#[test]
fn task_commit_recovers_every_action_before_record_boundary_without_duplicates() {
    use kleene_core::commit::{Boundary, Committer, Error};
    for boundary in
        [Boundary::IntentSaved, Boundary::ObjectSaved, Boundary::ReferencePublished, Boundary::IndexReconciled]
    {
        let tmp = tempfile::tempdir().unwrap();
        repository(tmp.path());
        let (patch, checks) = commit_inputs(tmp.path());
        let cfg = config(tmp.path(), "true");
        let interrupt = Interrupt::default();
        let service = Committer::new(&cfg, &interrupt);
        let interrupted = service.commit_observed("recover", "Change a", &patch, &checks, &mut |at| {
            if at == boundary { Err(Error::Rejected("simulated process exit".into())) } else { Ok(()) }
        });
        assert!(interrupted.is_err());
        let restored = service.resume("recover").unwrap();
        assert!(restored.complete, "{boundary:?}");
        assert_eq!(git_test(tmp.path(), &["rev-list", "--count", "HEAD"]), "2");
        assert_eq!(git_test(tmp.path(), &["diff", "--cached", "--name-only"]), "");
        assert_eq!(service.resume("recover").unwrap().commit, restored.commit);
    }
}
#[test]
fn task_commit_rechecks_the_commit_tree_instead_of_using_a_dirty_tree_pass() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    fs::write(tmp.path().join("b.txt"), "unrelated fix\n").unwrap();
    let (patch, mut checks) = commit_inputs(tmp.path());
    checks[0].command = "grep -q new a.txt && grep -q 'unrelated fix' b.txt".into();
    let head = git_test(tmp.path(), &["rev-parse", "HEAD"]);
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let result = kleene_core::commit::Committer::new(&cfg, &interrupt).commit("tree", "Change a", &patch, &checks);
    assert!(result.is_err());
    assert_eq!(git_test(tmp.path(), &["rev-parse", "HEAD"]), head);
}
#[test]
fn task_commit_refuses_preexisting_overlapping_changes() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    fs::write(tmp.path().join("a.txt"), "user change\n").unwrap();
    let (patch, checks) = commit_inputs(tmp.path());
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let error = kleene_core::commit::Committer::new(&cfg, &interrupt)
        .commit("overlap", "Change a", &patch, &checks)
        .unwrap_err();
    assert!(error.to_string().contains("Pre-existing changes overlap"));
    assert_eq!(git_test(tmp.path(), &["rev-list", "--count", "HEAD"]), "1");
}
#[test]
fn task_commit_recovery_refuses_a_moved_reference() {
    use kleene_core::commit::{Boundary, Committer, Error};
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let (patch, checks) = commit_inputs(tmp.path());
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let service = Committer::new(&cfg, &interrupt);
    let _ = service.commit_observed("moved", "Change a", &patch, &checks, &mut |at| {
        if at == Boundary::ReferencePublished { Err(Error::Rejected("crash".into())) } else { Ok(()) }
    });
    git_test(tmp.path(), &["commit", "--allow-empty", "-qm", "other process"]);
    let head = git_test(tmp.path(), &["rev-parse", "HEAD"]);
    assert!(service.resume("moved").is_err());
    assert_eq!(git_test(tmp.path(), &["rev-parse", "HEAD"]), head);
}
#[test]
fn task_commit_entry_point_runs_the_checked_commit_subprocess() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let edit = Reply {
        tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"old","new":"new"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "grep -q new a.txt || (echo 'FAIL a.txt'; exit 1)", vec![edit]);
    let mut io = Recorder::default();
    let result = session.run("task-commit", "Fix a.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "commit")));
    assert_eq!(git_test(tmp.path(), &["show", "HEAD:a.txt"]), "new");
    assert_eq!(git_test(tmp.path(), &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn task_commit_can_add_and_delete_files_without_leaking_other_staged_changes() {
    use kleene_core::{
        artifacts::{CheckSpec, snapshot::Snapshot},
        workspace::Patch,
    };
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let before = Snapshot::capture(tmp.path()).unwrap();
    fs::remove_file(tmp.path().join("a.txt")).unwrap();
    fs::write(tmp.path().join("new.txt"), "added\n").unwrap();
    let patch = Patch::between(&before, &Snapshot::capture(tmp.path()).unwrap());
    let checks = vec![CheckSpec {
        command: "test ! -e a.txt && grep -q added new.txt".into(),
        additional: None,
        base: before.id,
        pins: std::collections::BTreeMap::default(),
        requirement: "replace a".into(),
    }];
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    kleene_core::commit::Committer::new(&cfg, &interrupt).commit("new-files", "Replace a", &patch, &checks).unwrap();
    assert_eq!(git_test(tmp.path(), &["show", "HEAD:new.txt"]), "added");
    assert!(!git_test(tmp.path(), &["ls-tree", "--name-only", "HEAD"]).lines().any(|p| p == "a.txt"));
    assert_eq!(git_test(tmp.path(), &["diff", "--cached", "--name-only"]), "");
}
#[test]
fn task_commit_recovery_refuses_a_changed_working_file_before_publication() {
    use kleene_core::commit::{Boundary, Committer, Error};
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let (patch, checks) = commit_inputs(tmp.path());
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let service = Committer::new(&cfg, &interrupt);
    let _ = service.commit_observed("edited", "Change a", &patch, &checks, &mut |at| {
        if at == Boundary::IntentSaved { Err(Error::Rejected("crash".into())) } else { Ok(()) }
    });
    fs::write(tmp.path().join("a.txt"), "another edit\n").unwrap();
    assert!(service.resume("edited").unwrap_err().to_string().contains("Working file changed"));
    assert_eq!(git_test(tmp.path(), &["rev-list", "--count", "HEAD"]), "1");
}
#[test]
fn task_commit_does_not_publish_or_remove_someone_elses_index_lock() {
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let (patch, checks) = commit_inputs(tmp.path());
    let lock = tmp.path().join(".git/index.lock");
    fs::write(&lock, "other process").unwrap();
    let cfg = config(tmp.path(), "true");
    let interrupt = Interrupt::default();
    let result = kleene_core::commit::Committer::new(&cfg, &interrupt).commit("locked", "Change a", &patch, &checks);
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(&lock).unwrap(), "other process");
    assert_eq!(git_test(tmp.path(), &["rev-list", "--count", "HEAD"]), "1");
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
    let result =
        session.run("review-findings", "Review the new source", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn repository_investigations_continue_without_requesting_a_user_decision() {
    struct Inspect {
        inner: Scripted,
        prompts: Arc<Mutex<Vec<String>>>,
    }
    impl Model for Inspect {
        fn name(&self) -> &'static str {
            "inspect"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            interrupt: &Interrupt,
            on: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            self.prompts.lock().unwrap().push(serde_json::to_string(request.messages).unwrap());
            self.inner.complete(request, interrupt, on)
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call(
                "p",
                "plan_task",
                &json!({
                    "kind":"bug", "files":["a.txt"], "docs_required":false,
                    "uncertainties":[], "investigations":["Inspect a.txt and the existing check"]
                }),
            )],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
            ..Reply::default()
        },
    ];
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let model = Inspect {
        inner: Scripted { replies: Mutex::new(replies), seen: Arc::new(Mutex::new(Vec::new())) },
        prompts: prompts.clone(),
    };
    let mut session = Session::with_parts(
        config(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)"),
        Box::new(model),
        Arc::new(NoIndex),
        vec![],
    );

    let mut io = Recorder::default();
    let result = session.run("task", "Resolve the behavior of a.txt", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(!io.events.iter().any(|e| matches!(e, Event::PersonAsked { .. })));
    assert!(prompts.lock().unwrap().iter().skip(1).any(|text| text.contains("Inspect a.txt and the existing check")));
}

#[test]
fn planner_repairs_an_incomplete_schema_once_and_counts_both_attempts() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "broken").unwrap();
    let proposal = |value, prompt| Reply {
        tool_calls: vec![call("p", "plan_task", &value)],
        usage: Some(kleene_core::model::Usage { prompt, completion: 10, cached: None }),
        ..Reply::default()
    };
    let replies = vec![
        proposal(json!({"kind":"bug", "files":["a.txt"], "uncertainties":[]}), 100),
        proposal(
            json!({"kind":"bug", "files":["a.txt"], "docs_required":false,
            "uncertainties":[], "investigations":[]}),
            200,
        ),
        Reply {
            tool_calls: vec![call("e", "edit", &json!({"path":"a.txt","old":"broken","new":"fixed"}))],
            usage: Some(kleene_core::model::Usage { prompt: 7, completion: 3, cached: None }),
            ..Reply::default()
        },
    ];
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", replies);
    let result = session.run("task", "Resolve the behavior of a.txt", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 3);
    assert_eq!(result.stats.tokens_sent, 307);
    assert_eq!(result.stats.tokens_received, 23);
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
                    tool_calls: vec![call("read", "read", &json!({"path":"a.txt","start":*count,"end":*count}))],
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
        let result = session.run("review-findings", "Review a.txt", &mut io, &Interrupt::default());
        if !invalid && result.status != Status::Done {
            for event in &io.events {
                eprintln!("{event:?}");
            }
        }
        if invalid {
            assert_eq!(result.status, Status::Stuck, "{result:?}");
            assert!(result.findings.is_none());
            assert_eq!(result.stats.model_calls, 6);
        } else {
            assert_eq!(result.status, Status::Done, "{result:?}");
            assert_eq!(result.stats.model_calls, 5);
            assert_eq!(result.findings.unwrap().entries.len(), 1);
        }
    }
}

#[test]
fn test_writer_moves_from_bounded_inspection_to_writing_with_its_own_instructions() {
    struct Inspect {
        calls: Mutex<usize>,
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
            let messages = serde_json::to_string(request.messages).unwrap();
            assert!(!messages.contains("write a numbered plan"));
            assert!(!messages.contains("through `shell`"));
            if *count <= 3 {
                return Ok(Reply {
                    tool_calls: vec![call("r", "read", &json!({"path":"value.py","start":*count}))],
                    ..Reply::default()
                });
            }
            assert!(request.require_tool);
            let names: Vec<_> =
                request.tools.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
            assert_eq!(names, ["write", "edit"]);
            Ok(Reply {
                tool_calls: vec![call(
                    "w",
                    "write",
                    &json!({"path":"test_boundary.py","content":"import unittest\nfrom value import reorder\nclass Boundary(unittest.TestCase):\n    def test_equal(self):\n        self.assertTrue(reorder(3, 3))\n"}),
                )],
                ..Reply::default()
            })
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let check = "python3 -B -m unittest discover -s . -p 'test_*.py'";
    let (_, original) = write_tests(tmp.path(), "self.assertTrue(reorder(3, 3))", check);
    let mut session = Session::with_parts(
        config(tmp.path(), check),
        Box::new(Inspect { calls: Mutex::new(0) }),
        Arc::new(ReorderIndex),
        vec![],
    );
    let result = session.run(
        "test-write",
        "Write tests for reorder() in value.py",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 4);
    assert_eq!(fs::read_to_string(tmp.path().join("value.py")).unwrap(), original);
}

#[test]
fn semantic_review_plan_keeps_all_function_parts_instead_of_repacking_eight_bins() {
    struct Functions;
    impl CodeIndex for Functions {
        fn symbol(&self, _: &str) -> Vec<Hit> {
            vec![]
        }
        fn usages(&self, _: &str) -> Vec<Hit> {
            vec![]
        }
        fn implementations(&self, _: &str) -> Vec<Hit> {
            vec![]
        }
        fn search(&self, _: &str) -> Vec<Hit> {
            vec![]
        }
        fn outline(&self, _: &str) -> Vec<String> {
            ["alpha", "beta", "gamma", "delta"]
                .iter()
                .enumerate()
                .map(|(i, name)| format!(":{} {name} [function]", i * 20 + 1))
                .collect()
        }
    }
    struct Capture {
        units: Vec<kleene_core::split::Unit>,
        interrupt: Interrupt,
    }
    impl Io for Capture {
        fn emit(&mut self, event: Event) {
            if let Event::Delegated { units, .. } = event {
                self.units = units;
                self.interrupt.raise();
            }
        }
        fn answer(&mut self, _: u64) -> Answer {
            Answer::No { say: None }
        }
        fn mode(&mut self) -> Mode {
            Mode::Ask
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    repository(tmp.path());
    let paths = ["a.rs", "b.rs", "c.rs"];
    let mut source = String::new();
    for name in ["alpha", "beta", "gamma", "delta"] {
        write!(source, "fn {name}() {{\n let value = 1;\n}}\n{}", "\n".repeat(17)).unwrap();
    }
    for path in paths {
        fs::write(tmp.path().join(path), &source).unwrap();
    }
    git_test(tmp.path(), &["add", "."]);
    git_test(tmp.path(), &["commit", "-qm", "functions"]);
    for path in paths {
        fs::write(tmp.path().join(path), source.replace("value = 1", "value = 2")).unwrap();
    }
    let original = kleene_core::project::diff::parse(&git_test(tmp.path(), &["diff", "-U5", "HEAD"]));
    assert_eq!(original.iter().map(|f| f.hunks.len()).sum::<usize>(), 12);
    let mut cfg = config(tmp.path(), "true");
    cfg.check = None;
    cfg.split.review_lines = 0;
    let model = Scripted {
        replies: Mutex::new(vec![Reply {
            tool_calls: vec![call(
                "p",
                "propose_units",
                &json!({"units":[{"goal":"Review value changes", "files":paths}]}),
            )],
            ..Reply::default()
        }]),
        seen: Arc::new(Mutex::new(vec![])),
    };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(Functions), vec![]);
    let interrupt = Interrupt::default();
    let mut io = Capture { units: vec![], interrupt: interrupt.clone() };
    session.run("review", "Review changes", &mut io, &interrupt);
    assert_eq!(io.units.len(), 12);
    let actual: Vec<_> = io
        .units
        .iter()
        .flat_map(|u| u.review_input.as_ref().unwrap())
        .flat_map(|f| f.hunks.iter().map(|h| (f.path.clone(), h.clone())))
        .collect();
    let expected: Vec<_> = original.iter().flat_map(|f| f.hunks.iter().map(|h| (f.path.clone(), h.clone()))).collect();
    assert_eq!(actual, expected);
    assert!(io.units.iter().all(|u| u.analysis_effort == Some(Effort::Low) && u.analysis_tokens.is_none()));
}

#[test]
fn a_candidate_in_a_shared_original_hunk_is_forwarded_to_the_parent_without_becoming_a_child_finding() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.rs"), "own_change();\n").unwrap();
    fs::write(tmp.path().join("b.rs"), "shared_change();\n").unwrap();
    let input = |path: &str, text: &str| {
        kleene_core::project::diff::parse(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old();\n+{text}\n"
        ))
    };
    let mut cfg = config(tmp.path(), "true");
    cfg.check = None;
    let model = Scripted {
        replies: Mutex::new(vec![
            Reply { content: "bug b.rs:1 candidate in shared helper\nOutcome: done".into(), ..Reply::default() },
            Reply {
                tool_calls: vec![call(
                    "r",
                    "review_report",
                    &json!({"findings":[{"path":"b.rs","line":1,"problem":"Shared candidate","scenario":"A concrete input","fix":"Check helper","evidence":{"start":1,"end":1}}],"needs":[]}),
                )],
                ..Reply::default()
            },
        ]),
        seen: Arc::new(Mutex::new(vec![])),
    };
    let mut session = Session::with_parts(cfg, Box::new(model), Arc::new(NoIndex), vec![]);
    let unit = kleene_core::split::Unit {
        name: "own".into(),
        flow: "review".into(),
        task: "Review a.rs".into(),
        files: vec!["a.rs".into()],
        access: kleene_core::split::Access::Read,
        review_input: Some(input("a.rs", "own_change();")),
        review_context: input("b.rs", "shared_change();"),
        ..Default::default()
    };
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.answer, "No confirmed findings.\n\nOutcome: done");
    let forwarded = result.findings.unwrap();
    assert_eq!(forwarded.entries.len(), 1);
    assert_eq!(forwarded.entries[0].proposal.path, "b.rs");
    assert_eq!(forwarded.entries[0].source, "shared_change();");
    assert!(forwarded.entries[0].proposal.message.contains("Shared candidate"));
}
