//! The engine end to end with a scripted model: the fix flow and the chat flow.

use kleene_core::budget::Budget;
use kleene_core::code_index::{CodeIndex, Hit};
use kleene_core::config::{Config, Endpoint, Limits, Mode};
use kleene_core::events::{Answer, Event, Status};
use kleene_core::memory::MemoryDirs;
use kleene_core::model::{Delta, Effort, Model, ModelError, Reply, Request, ToolCall};
use kleene_core::{Interrupt, Io, Session};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

struct Scripted {
    replies: Mutex<Vec<Reply>>,
    seen: Seen,
}

struct RecordedRequest {
    messages: Vec<serde_json::Value>,
    effort: Effort,
    tools: serde_json::Value,
    max_tokens: u32,
    require_tool: bool,
    /// The name of the schema the answer was to be decoded to.
    schema: Option<String>,
}

impl Model for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn complete(&self, request: &Request<'_>, _: &Interrupt, on: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        self.seen.lock().unwrap().push(RecordedRequest {
            messages: request.messages.to_vec(),
            effort: request.effort,
            tools: request.tools.clone(),
            max_tokens: request.max_tokens,
            require_tool: request.require_tool,
            schema: request.schema.map(|(name, _)| name.to_string()),
        });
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
}

impl Io for Recorder {
    fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        Answer::Yes
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
}

fn config(root: &Path, check: &str) -> Config {
    // Exercise implementation stages without the public task coordinator.
    let flows = root.join(".kleene/test-flows");
    fs::create_dir_all(&flows).unwrap();
    fs::write(flows.join("implement-stage.toml"), include_str!("../flows/developer/implement.toml")).unwrap();
    fs::write(flows.join("repair.toml"), include_str!("../flows/developer/fix.toml")).unwrap();
    Config {
        general_agent: false,
        choose_by_model: true,
        root: root.to_path_buf(),
        languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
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
        reviewer: None,
        scratch_dir: Some(root.join("..").join(format!("{}-samples", root.file_name().unwrap().to_string_lossy()))),
    }
}

fn call(id: &str, name: &str, args: &serde_json::Value) -> ToolCall {
    ToolCall { id: id.into(), name: name.into(), arguments: args.to_string() }
}

fn report(findings: serde_json::Value, needs: serde_json::Value) -> Reply {
    let args =
        serde_json::Value::Object(serde_json::Map::from_iter([("findings".into(), findings), ("needs".into(), needs)]));
    Reply { tool_calls: vec![call("report", "review_report", &args)], ..Reply::default() }
}

type Seen = Arc<Mutex<Vec<RecordedRequest>>>;

fn session(root: &Path, check: &str, replies: Vec<Reply>) -> (Session, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen: Arc::clone(&seen) });
    (Session::with_parts(config(root, check), model, Arc::new(NoIndex), Vec::new()), seen)
}

#[test]
fn a_plain_review_request_uses_the_diff_harness_and_keeps_the_report_for_followups() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("price.rs"), "pub fn price() -> u32 { 10 }\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "price.rs"],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    }
    fs::write(tmp.path().join("price.rs"), "pub fn price() -> u32 { 12 }\n").unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: r#"{"changes_only":true}"#.into(), ..Reply::default() },
            Reply { content: "No findings.".into(), ..Reply::default() },
            report(json!([]), json!([])),
            Reply {
                tool_calls: vec![call("followup", "choose_flow", &json!({"flow": "chat", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: "The review reported no findings.".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "please review underdy changes", &mut io, &Interrupt::default());
    assert_eq!(result.flow, "review");
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 4, "classification, scope, analysis and validated report");
    assert!(io.events.iter().any(|e| matches!(e, Event::RunFinished { result } if result.stats.model_calls == 4)));
    assert!(io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, .. } if title.starts_with("Diff("))));
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title.starts_with("Shell("))));
    io.events.clear();
    let followup = session.run("auto", "так и", &mut io, &Interrupt::default());
    assert_eq!(followup.status, Status::Done, "{followup:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 6, "classification and one answer, without repeating the review");
    assert!(
        seen[5].messages.iter().any(|m| m["content"].as_str().is_some_and(|s| s.contains("No confirmed findings.")))
    );
    assert!(seen[5].messages.iter().any(|m| m["role"] == "user" && m["content"] == "так и"));
    assert!(seen[5].tools.as_array().unwrap().is_empty());
    assert_eq!(seen[5].effort, Effort::None);
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title != "Choose workflow")));
}

/// A repository with `backend/price.rs` committed and then changed, and an instruction file beside it.
fn changed_backend() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("backend")).unwrap();
    fs::write(tmp.path().join("backend/price.rs"), "pub fn price() -> u32 { 10 }\n").unwrap();
    fs::write(tmp.path().join("backend/AGENTS.md"), "Prices are whole cents, never floats.\n").unwrap();
    fs::write(tmp.path().join("frontend.md"), "unrelated\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    }
    fs::write(tmp.path().join("backend/price.rs"), "pub fn price() -> u32 { 12 }\n").unwrap();
    tmp
}

#[test]
fn a_review_that_was_to_be_posted_and_could_not_be_is_not_done_and_keeps_its_report() {
    let tmp = changed_backend();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call(
                    "route",
                    "choose_flow",
                    &json!({"flow": "review", "project": "current", "intent": "read", "publish": true}),
                )],
                ..Reply::default()
            },
            Reply { content: r#"{"changes_only":true}"#.into(), ..Reply::default() },
            Reply { content: "No findings.".into(), ..Reply::default() },
            report(json!([]), json!([])),
        ],
    );
    let mut io = Recorder::default();
    let result =
        session.run("auto", "review my changes and post the result as a comment", &mut io, &Interrupt::default());
    assert_eq!(result.flow, "review");
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    let reason = result.reason.clone().unwrap_or_default();
    assert!(reason.contains("its comment was not posted") && reason.contains("names no pull request"), "{reason}");
    assert!(result.answer.contains("No confirmed findings."), "the report is still the answer: {result:?}");
    assert!(io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, ok: false, .. } if title == "Comment")));
    // The instruction file beside the changed file went before the review, under its path.
    let seen = seen.lock().unwrap();
    let analysis = seen[2].messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
    assert!(analysis.contains("## From backend/AGENTS.md\nPrices are whole cents, never floats."), "{analysis}");
}

/// A `gh` of the test's own, first on `PATH`: a pull request `acme/api#7` that changes `price.rs`, a root
/// `AGENTS.md` at its base, and `pr comment` that keeps the body it was given in `posted.md` beside it.
/// Held by a test while its `gh` is first on `PATH`: `PATH` is the process's, and two tests that each put their
/// own `gh` first at once would run each other's.
static ON_PATH: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn fake_gh() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"#!/bin/sh
here=$(dirname "$0")
case "$1 $2" in
  "pr diff") printf 'diff --git a/price.rs b/price.rs\n--- a/price.rs\n+++ b/price.rs\n@@ -1 +1 @@\n-pub fn price() -> u32 { 10 }\n+pub fn price() -> u32 { 12 }\n' ;;
  "pr view") echo "hint: noise on the way"; echo 0123456789abcdef0123456789abcdef01234567 ;;
  "pr comment") while [ "$1" != "--body-file" ]; do shift; done; cp "$2" "$here/posted.md"
    echo https://github.com/acme/api/pull/7#issuecomment-1 ;;
  api*) case "$2" in *git/trees/*) echo AGENTS.md ;; *contents/AGENTS.md*) echo "Prices are whole cents." ;; esac ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
"#;
    let gh = dir.path().join("gh");
    fs::write(&gh, script).unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&gh).status().unwrap();
    dir
}

#[test]
fn a_review_given_is_posted_when_asked_after_it_without_reviewing_again() {
    let _on_path = ON_PATH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let gh = fake_gh();
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: only prepends a folder holding `gh` alone; other tests' programs are still found.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", gh.path().display())) };
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: "No findings.".into(), ..Reply::default() },
            report(json!([]), json!([])),
            Reply {
                tool_calls: vec![call(
                    "again",
                    "choose_flow",
                    &json!({"flow": "service", "project": "current", "intent": "operation", "publish": true}),
                )],
                ..Reply::default()
            },
        ],
    );
    let mut io = Recorder::default();
    let review = session.run("auto", "review https://github.com/acme/api/pull/7", &mut io, &Interrupt::default());
    assert_eq!(review.status, Status::Done, "{review:?}");
    assert!(!gh.path().join("posted.md").exists(), "nobody asked to post it");
    let analysis = seen.lock().unwrap()[1].messages.iter().filter_map(|m| m["content"].as_str()).collect::<String>();
    assert!(analysis.contains("## From AGENTS.md\nPrices are whole cents."), "{analysis}");
    assert!(analysis.contains("belong to the checkout here, which is another repository"), "{analysis}");
    let posted = session.run("auto", "please post comment", &mut io, &Interrupt::default());
    assert_eq!(posted.status, Status::Done, "{posted:?}");
    assert!(posted.summary.contains("https://github.com/acme/api/pull/7#issuecomment-1"), "{posted:?}");
    assert!(fs::read_to_string(gh.path().join("posted.md")).unwrap().contains("No confirmed findings."));
    assert_eq!(seen.lock().unwrap().len(), 4, "the chooser only: the review is not done again");
    assert!(
        io.events.iter().any(|e| matches!(e, Event::PermissionAsked { title, .. } if title.starts_with("Comment(")))
    );
}

#[test]
fn a_kept_review_is_posted_after_the_conversation_is_resumed_in_another_session() {
    let _on_path = ON_PATH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let gh = fake_gh();
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: only prepends a folder holding `gh` alone; other tests' programs are still found.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", gh.path().display())) };
    let tmp = tempfile::tempdir().unwrap();
    let kept = tempfile::tempdir().unwrap();
    let with_kept = |replies: Vec<Reply>| {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let model = Box::new(Scripted { replies: Mutex::new(replies), seen: Arc::clone(&seen) });
        let config = Config { sessions_dir: Some(kept.path().to_path_buf()), ..config(tmp.path(), "true") };
        (Session::with_parts(config, model, Arc::new(NoIndex), Vec::new()), seen)
    };
    let (mut first, _) = with_kept(vec![
        Reply {
            tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
            ..Reply::default()
        },
        Reply { content: "No findings.".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let review = first.run("auto", "review https://github.com/acme/api/pull/7", &mut io, &Interrupt::default());
    assert_eq!(review.status, Status::Done, "{review:?}");
    drop(first);
    // (The review was kept in memory alone: a resumed conversation had nothing to post.)
    let (mut second, seen) = with_kept(vec![Reply {
        tool_calls: vec![call(
            "again",
            "choose_flow",
            &json!({"flow": "service", "project": "current", "intent": "operation", "publish": true}),
        )],
        ..Reply::default()
    }]);
    second.handle(kleene_core::events::Command::Resume { id: None }, &mut io, &Interrupt::default());
    let posted = second.run("auto", "please post comment", &mut io, &Interrupt::default());
    assert_eq!(posted.status, Status::Done, "{posted:?}");
    assert!(posted.summary.contains("https://github.com/acme/api/pull/7#issuecomment-1"), "{posted:?}");
    assert!(fs::read_to_string(gh.path().join("posted.md")).unwrap().contains("No confirmed findings."));
    assert_eq!(seen.lock().unwrap().len(), 1, "the chooser only: the review is not done again");
}

#[test]
fn a_review_nobody_asked_to_post_posts_nothing() {
    let tmp = changed_backend();
    let (mut session, _) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: r#"{"changes_only":true}"#.into(), ..Reply::default() },
            Reply { content: "No findings.".into(), ..Reply::default() },
            report(json!([]), json!([])),
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "review my changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title == "Comment")));
}

#[test]
fn automatic_routing_uses_the_models_choice_instead_of_request_keywords() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "chat", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: "Which changes do you mean?".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "please review changes", &mut io, &Interrupt::default());
    assert_eq!(result.flow, "chat");
    assert_eq!(result.stats.model_calls, 2);
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title == "Diff")));
    assert!(seen.lock().unwrap()[1].messages.iter().any(|m| m["content"] == "please review changes"));
}

#[test]
fn a_request_no_workflow_is_for_goes_to_the_model_as_it_was_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "plain", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: "A sonnet, then.".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "write a sonnet about Tuesdays", &mut io, &Interrupt::default());
    assert_eq!((result.flow.as_str(), result.answer.as_str()), ("plain", "A sonnet, then."));
    assert_eq!(result.stats.model_calls, 2, "the choice and the request, nothing else");
    // Nothing of kleene's between the model and the request: no prompt, no tool.
    let seen = seen.lock().unwrap();
    assert_eq!(seen[1].messages, vec![json!({"role": "user", "content": "write a sonnet about Tuesdays"})]);
    assert_eq!(seen[1].tools, json!([]));
}

#[test]
fn speech_that_is_no_request_is_said_to_be_an_aside_and_nothing_is_done() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![Reply {
            tool_calls: vec![call("route", "choose_flow", &json!({"flow": "aside", "project": "current"}))],
            ..Reply::default()
        }],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "и вообще я ему говорю, приходи в четверг", &mut io, &Interrupt::default());
    assert_eq!((result.flow.as_str(), result.status), ("aside", Status::Done));
    assert!(result.reason.unwrap().contains("ignored"));
    assert_eq!(seen.lock().unwrap().len(), 1, "the choice, and no work");
}

#[test]
fn a_question_about_the_repository_is_one_turn_with_reading_tools() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("labels.rs"), "pub const SAVE: &str = \"Save\";\n").unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "explore", "project": "current"}))],
                ..Reply::default()
            },
            Reply { tool_calls: vec![call("look", "read", &json!({"path": "labels.rs"}))], ..Reply::default() },
            Reply { content: "labels.rs:1 holds \"Save\".".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "which labels are there?", &mut io, &Interrupt::default());
    assert_eq!((result.flow.as_str(), result.status), ("chat", Status::Done));
    assert_eq!(result.answer, "labels.rs:1 holds \"Save\".");
    // No plan and no assessment stand between the question and the answer.
    assert_eq!(result.stats.model_calls, 3);
    let offered = seen.lock().unwrap()[1].tools.to_string();
    assert!(offered.contains("\"matches\"") && offered.contains("\"shell\""));
    assert!(!offered.contains("\"edit\"") && !offered.contains("\"write\""), "a question changes no file");
    assert!(!offered.contains("\"start_agent\""), "and starts no agents");
}

#[test]
fn a_folders_instructions_reach_the_model_once_when_it_first_opens_a_file_there() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("backend/docs")).unwrap();
    fs::write(tmp.path().join("backend/a.rs"), "pub fn a() {}\n").unwrap();
    fs::write(tmp.path().join("backend/b.rs"), "pub fn b() {}\n").unwrap();
    fs::write(tmp.path().join("backend/AGENTS.md"), "Backend rules: see @docs/style.md\n").unwrap();
    fs::write(tmp.path().join("backend/docs/style.md"), "Use u32 for prices.\n").unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "explore", "project": "current"}))],
                ..Reply::default()
            },
            Reply { tool_calls: vec![call("one", "read", &json!({"path": "backend/a.rs"}))], ..Reply::default() },
            Reply { tool_calls: vec![call("two", "read", &json!({"path": "backend/b.rs"}))], ..Reply::default() },
            Reply { content: "Two functions.".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("auto", "what is in the backend?", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    let said = |i: usize| seen[i].messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
    let first = said(2);
    assert!(first.contains("## From backend/AGENTS.md\nBackend rules: see @docs/style.md"), "{first}");
    assert!(first.contains("### Imported from @docs/style.md\nUse u32 for prices."), "{first}");
    assert_eq!(said(3).matches("Backend rules").count(), 1, "given once, not again for b.rs");
    assert!(
        io.events.iter().any(|e| matches!(e, Event::Note { text, .. } if text == "Instructions: backend/AGENTS.md"))
    );
}

/// A person who types messages while the run works: the `n`th time the run looks, the messages for it.
#[derive(Default)]
struct Typing {
    inner: Recorder,
    looks: usize,
    at: Vec<(usize, &'static str)>,
    unheard: Vec<String>,
    /// Stops the run when a message is typed (as one who types, then presses Esc).
    stop: Option<Interrupt>,
}

impl Io for Typing {
    fn emit(&mut self, event: Event) {
        self.inner.emit(event);
    }
    fn answer(&mut self, id: u64) -> Answer {
        self.inner.answer(id)
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
    fn added(&mut self) -> Vec<kleene_core::engine::Added> {
        self.looks += 1;
        let looks = self.looks;
        if let Some(stop) = self.stop.as_ref().filter(|_| self.at.iter().any(|(at, _)| *at == looks)) {
            stop.raise();
        }
        self.at
            .iter()
            .filter(|(at, _)| *at == looks)
            .map(|(_, text)| kleene_core::engine::Added { text: (*text).into(), publish: false })
            .collect()
    }
    fn unheard(&mut self, texts: Vec<String>) {
        self.unheard.extend(texts);
    }
}

#[test]
fn a_message_typed_while_the_run_works_is_read_by_its_next_model_call() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("labels.rs"), "pub const SAVE: &str = \"Save\";\n").unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "explore", "project": "current"}))],
                ..Reply::default()
            },
            // The chooser reads the added message: nothing to post.
            Reply {
                tool_calls: vec![call("hear", "choose_flow", &json!({"flow": "chat", "project": "current"}))],
                ..Reply::default()
            },
            Reply { content: "Only labels.rs: \"Save\".".into(), ..Reply::default() },
        ],
    );
    let mut io = Typing { at: vec![(1, "only the labels, please")], ..Typing::default() };
    let result = session.run("auto", "what is in here?", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    let said = seen[2].messages.iter().filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n");
    assert!(said.contains("The person added while you worked") && said.contains(": only the labels, please"), "{said}");
    assert!(io.unheard.is_empty(), "the model read it");
}

#[test]
fn and_post_a_comment_typed_while_a_review_works_posts_it_when_it_is_done() {
    let _on_path = ON_PATH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let gh = fake_gh();
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: only prepends a folder holding `gh` alone; other tests' programs are still found.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", gh.path().display())) };
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
                ..Reply::default()
            },
            Reply {
                tool_calls: vec![call(
                    "hear",
                    "choose_flow",
                    &json!({"flow": "review", "project": "current", "intent": "read", "publish": true}),
                )],
                ..Reply::default()
            },
            Reply { content: "No findings.".into(), ..Reply::default() },
            report(json!([]), json!([])),
        ],
    );
    let mut io = Typing { at: vec![(1, "and post comment to PR")], ..Typing::default() };
    let result = session.run("auto", "review https://github.com/acme/api/pull/7", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(fs::read_to_string(gh.path().join("posted.md")).unwrap().contains("No confirmed findings."));
    assert!(io.unheard.is_empty(), "the request was the run's own");
}

#[test]
fn a_message_no_model_call_read_before_the_run_ended_is_asked_next() {
    let (_tmp, mut session, _) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    // Looks: diff, context, evidence, analysis, validation: added at the last, which reads no conversation.
    let mut io = Typing { at: vec![(5, "then fix it")], ..Typing::default() };
    let result = session.run("review", "Review the changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(io.unheard, ["then fix it"]);
}

/// A person who answers a question with these words.
struct Answering(Recorder, &'static str);

impl Io for Answering {
    fn emit(&mut self, event: Event) {
        self.0.emit(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        Answer::Text { text: self.1.into() }
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
}

#[test]
fn the_model_asks_the_person_and_goes_on_with_the_answer_in_the_same_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let ask = |id: &str| {
        let args =
            json!({"question": format!("Which strings? ({id})"), "options": ["Not translated", "Translated badly"]});
        Reply { tool_calls: vec![call(id, "ask", &args)], ..Reply::default() }
    };
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![call("route", "choose_flow", &json!({"flow": "explore", "project": "current"}))],
                ..Reply::default()
            },
            ask("first"),
            Reply {
                tool_calls: vec![call(
                    "keep",
                    "memory_add",
                    &json!({"block": "project", "text": "\"without translation\" means missing from the table"}),
                )],
                ..Reply::default()
            },
            ask("second"),
            ask("third"),
            Reply { content: "None are missing.".into(), ..Reply::default() },
        ],
    );
    let mut io = Answering(Recorder::default(), "1");
    let result = session.run("auto", "find the strings without translation", &mut io, &Interrupt::default());
    assert_eq!((result.status, result.answer.as_str()), (Status::Done, "None are missing."));
    let asked: Vec<&str> =
        io.0.events
            .iter()
            .filter_map(|e| if let Event::PersonAsked { question, .. } = e { Some(question.as_str()) } else { None })
            .collect();
    assert_eq!(asked.len(), 2, "a request asks twice at most");
    assert!(asked[0].contains("Which strings?") && asked[0].contains("1. Not translated"));
    let told = |index: usize| serde_json::Value::from(seen.lock().unwrap()[index].messages.clone()).to_string();
    assert!(told(2).contains("The person answered: Not translated"), "a number picks the option");
    assert!(told(5).contains("You have asked enough"));
    // The answer kept is there for the next request's routing.
    let kept = fs::read_to_string(tmp.path().join(".kleene/memory/project.md")).unwrap();
    assert!(kept.contains("means missing from the table"));
    session.run("auto", "again", &mut io, &Interrupt::default());
    let routing = told(6);
    assert!(routing.contains("means missing from the table"));
}

fn review_session(replies: Vec<Reply>) -> (tempfile::TempDir, Session, Seen) {
    let tmp = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(tmp.path()).status().unwrap().success());
    fs::write(tmp.path().join("price.rs"), "pub fn price() -> u32 { 12 }\n").unwrap();
    // These tests exercise diff/report validation; scope resolution is tested
    // separately against the unmodified public flow below.
    let (session, seen) = session(tmp.path(), "true", replies);
    let mut flow: toml::Value = toml::from_str(include_str!("../flows/developer/review.toml")).unwrap();
    flow["start"] = "diff".into();
    let discovery = ["message", "scope", "scope_files", "scope_now"];
    flow["states"].as_table_mut().unwrap().retain(|name, _| !discovery.contains(&name));
    flow["rules"].as_array_mut().unwrap().retain(|rule| !discovery.contains(&rule["from"].as_str().unwrap()));
    fs::write(tmp.path().join(".kleene/test-flows/review.toml"), toml::to_string(&flow).unwrap()).unwrap();
    (tmp, session, seen)
}

fn reasoning_only() -> Reply {
    Reply { finish: Some("length".into()), reasoning: "still thinking".into(), ..Reply::default() }
}

#[test]
fn an_exhausted_review_asks_for_a_final_answer_without_doubling_reasoning() {
    let (_tmp, mut session, seen) = review_session(vec![
        reasoning_only(),
        Reply { content: "No findings.\nOutcome: done".into(), finish: Some("stop".into()), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "Review the changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 3);
    assert!(result.answer.contains("No confirmed findings."));
    let seen = seen.lock().unwrap();
    assert_eq!((seen[0].effort, seen[0].max_tokens), (Effort::High, 8192));
    assert_eq!((seen[1].effort, seen[1].max_tokens), (Effort::None, 8192));
    let notes = seen[1].messages.last().unwrap()["content"].as_str().unwrap();
    let notes: serde_json::Value = serde_json::from_str(notes).unwrap();
    assert_eq!(notes["analysis_notes"], "still thinking");
    assert_eq!(notes["notes_truncated"], false);
    assert!(!json!(seen[2].messages).to_string().contains("still thinking"), "notes stay out of report history");
    let answers: Vec<_> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Answer { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(answers, [&result.answer], "only the accepted report is published");
    assert!(io.events.iter().any(|e| matches!(e, Event::Note { tone: kleene_core::events::Tone::Warning, .. })));
}

#[test]
fn empty_or_truncated_reviews_never_pass_the_audit() {
    for final_reply in [
        reasoning_only(),
        Reply::default(),
        Reply { content: "No findings.".into(), finish: Some("length".into()), ..Reply::default() },
    ] {
        let (_tmp, mut session, _) = review_session(vec![reasoning_only(), final_reply]);
        let mut io = Recorder::default();
        let result = session.run("review", "Review the changes", &mut io, &Interrupt::default());
        assert_eq!(result.status, Status::Stuck, "{result:?}");
        assert_eq!(result.stats.model_calls, 2);
        assert!(result.reason.as_deref().unwrap().contains("incomplete"));
        assert!(
            !io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, ok: true, .. } if title == "Audit"))
        );
    }
}

#[test]
fn an_outcome_only_draft_gets_one_recovery_and_still_requires_a_validated_report() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply {
            content: "Outcome: done".into(),
            reasoning: "The changed function preserves behavior.".into(),
            ..Reply::default()
        },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "Review changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 3);
    assert_eq!(seen.lock().unwrap()[1].effort, Effort::None);
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::Answer { .. })).count(), 1);
}

#[test]
fn an_outcome_marker_or_unresolved_evidence_is_not_a_review_report() {
    for text in ["Outcome: done", "Need: missing.rs", "**bug** `missing.rs:1` Missing evidence.\nOutcome: done"] {
        let replies = vec![Reply { content: text.into(), ..Reply::default() }; 3];
        let (_tmp, mut session, _) = review_session(replies);
        let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
        assert_eq!(result.status, Status::Stuck, "{text}: {result:?}");
        // At most one more call once lookups are used up, told to write the review.
        assert!(result.stats.model_calls <= 6, "{text}: {} calls", result.stats.model_calls);
    }
}

/// A repository with everything committed: nothing changed to review.
fn committed_session(replies: Vec<Reply>) -> (tempfile::TempDir, Session, Seen) {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("setup.rs"), "pub fn export_setup() -> String { String::new() }\n").unwrap();
    fs::write(tmp.path().join("other.rs"), "pub fn other() {}\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "init",
        ],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    }
    let (session, seen) = session(tmp.path(), "true", replies);
    (tmp, session, seen)
}

#[test]
fn a_review_of_named_code_explores_to_find_it_and_reviews_its_files_whole() {
    let (_tmp, mut session, seen) = committed_session(vec![
        Reply { tool_calls: vec![call("s", "search", &json!({"query":"export_setup"}))], ..Reply::default() },
        Reply { content: r#"["setup.rs"]"#.into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "проревьюй процесс export/import", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(
        io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, view, .. }
            if title == "Scope" && format!("{view:?}").contains("setup.rs") && !format!("{view:?}").contains("other.rs"))),
        "the files the model found are what is reviewed"
    );
    let seen = seen.lock().unwrap();
    assert!(!seen[0].tools.as_array().unwrap().is_empty(), "it explores with tools first");
    assert!(json!(seen[0].messages).to_string().contains("проревьюй процесс export/import"), "it sees the request");
    let review = json!(seen[2].messages).to_string();
    assert!(review.contains("+pub fn export_setup()") && !review.contains("+pub fn other()"), "{review}");
}

#[test]
fn a_review_whose_explorer_gives_no_list_reviews_the_files_it_opened() {
    let (_tmp, mut session, seen) = committed_session(vec![
        Reply { tool_calls: vec![call("o", "outline", &json!({"path":"setup.rs"}))], ..Reply::default() },
        Reply { content: "The export lives in setup.rs, I should look further.".into(), ..Reply::default() },
        // Asked once more for the list in its schema; an endpoint that does
        // not decode to schemas may answer in words again.
        Reply { content: "It is in setup.rs.".into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review the export logic", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen[1].schema, None, "a state that may still call tools is not decoded to a schema");
    assert_eq!(seen[2].schema.as_deref(), Some("scope"));
    assert!(seen[2].tools.as_array().unwrap().is_empty() && seen[2].effort == Effort::None);
    let review = json!(seen[3].messages).to_string();
    assert!(review.contains("+pub fn export_setup()") && !review.contains("+pub fn other()"), "{review}");
}

#[test]
fn a_scope_naming_a_file_that_is_not_there_reviews_the_files_that_are() {
    let (_tmp, mut session, seen) = committed_session(vec![
        Reply { tool_calls: vec![call("s", "search", &json!({"query":"export_setup"}))], ..Reply::default() },
        Reply { content: r#"["setup.rs", "src/guessed.rs"]"#.into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review the export logic", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(
        io.events.iter().any(|e| matches!(e, Event::Note { text, .. } if text.contains("src/guessed.rs"))),
        "the name left out is said"
    );
    assert!(json!(seen.lock().unwrap()[2].messages).to_string().contains("+pub fn export_setup()"));
}

#[test]
fn a_scope_answered_in_words_is_read_from_its_answer_in_the_schema() {
    let (_tmp, mut session, seen) = committed_session(vec![
        Reply { tool_calls: vec![call("o", "outline", &json!({"path":"other.rs"}))], ..Reply::default() },
        Reply { content: "The export is implemented in setup.rs.".into(), ..Reply::default() },
        Reply { content: r#"["setup.rs"]"#.into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review the export logic", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen[2].schema.as_deref(), Some("scope"));
    assert!(json!(seen[2].messages).to_string().contains("could not be read as the required JSON"));
    // The list, not the file it happened to open, is what is reviewed.
    let review = json!(seen[3].messages).to_string();
    assert!(review.contains("+pub fn export_setup()") && !review.contains("+pub fn other()"), "{review}");
}

#[test]
fn a_review_of_changes_with_nothing_changed_ends_without_reviewing() {
    let (_tmp, mut session, seen) =
        committed_session(vec![Reply { content: r#"{"changes_only":true}"#.into(), ..Reply::default() }]);
    let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(seen.lock().unwrap().len(), 1, "one call finds there is nothing to review");
    assert!(result.summary.contains("No changes to review"), "{result:?}");
}

#[test]
fn an_unresolved_code_review_never_succeeds_as_an_empty_diff() {
    for answer in ["[]", "I could not find it.", r#"["missing.rs"]"#, r#"{"changes_only":false}"#] {
        let (_tmp, mut session, _) = committed_session(vec![Reply { content: answer.into(), ..Reply::default() }]);
        let mut io = Recorder::default();
        let result = session.run("review", "найди связанный код и проревьювь", &mut io, &Interrupt::default());
        assert_eq!(result.status, Status::Stuck, "{answer}: {result:?}");
        assert!(result.reason.as_deref().unwrap().contains("scope"));
        assert!(result.answer.is_empty() && result.summary.is_empty());
        assert!(!io.events.iter().any(|e| matches!(e, Event::Answer { .. })));
    }
}

#[test]
fn a_review_followup_receives_the_original_subject_and_the_recorded_outcome() {
    let route = |flow| Reply {
        tool_calls: vec![call("route", "choose_flow", &json!({"flow": flow, "project": "current"}))],
        ..Reply::default()
    };
    let (_tmp, mut session, seen) = committed_session(vec![
        route("review"),
        Reply { content: r#"["setup.rs"]"#.into(), ..Reply::default() },
        Reply { content: "Private analysis: export returns empty data.".into(), ..Reply::default() },
        report(json!([]), json!([])),
        route("chat"),
        Reply {
            content: "Подтверждённых багов не найдено; это не гарантия их отсутствия.".into(), ..Reply::default()
        },
        route("review"),
        Reply { content: r#"["setup.rs"]"#.into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    for task in ["проревьювь процесс import export на наличие багов", "нет багов?", "найди связанный код и проревьювь"]
    {
        let result = session.run("auto", task, &mut io, &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 10);
    let chat = &seen[5];
    assert!(chat.tools.as_array().unwrap().is_empty());
    let record = chat
        .messages
        .iter()
        .filter_map(|m| m["content"].as_str())
        .find(|s| s.starts_with("Recorded workflow result:"))
        .unwrap();
    let metadata: serde_json::Value =
        serde_json::from_str(record.lines().next().unwrap().strip_prefix("Recorded workflow result: ").unwrap())
            .unwrap();
    assert_eq!(metadata["status"], "done");
    assert_eq!(metadata["report_present"], true);
    assert!(record.contains("No confirmed findings."));
    let scope = json!(seen[7].messages).to_string();
    assert!(scope.contains("процесс import export"), "{scope}");
    assert!(scope.contains("найди связанный код и проревьювь"));
    assert!(scope.contains("No confirmed findings."));
    assert!(!scope.contains("Private analysis:"), "unvalidated drafts must not enter followups");
}

#[test]
fn a_delegated_review_of_existing_code_keeps_its_assigned_file() {
    let (_tmp, mut session, seen) = committed_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let result = session.run_unit(
        &kleene_core::split::Unit {
            access: kleene_core::split::Access::Read,
            flow: "review".into(),
            task: "найди связанный код и проревьювь".into(),
            files: vec!["setup.rs".into()],
            ..Default::default()
        },
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "the parent scope is reused without rediscovery");
    let review = json!(seen[0].messages).to_string();
    assert!(review.contains("+pub fn export_setup()"));
    assert!(!review.contains("+pub fn other()"));
}

#[test]
fn every_scoped_file_is_reviewed_even_when_only_one_fits_the_initial_prompt() {
    for count in [2, 6] {
        let names: Vec<_> = (0..count).map(|i| format!("part{i}.rs")).collect();
        let mut replies = vec![Reply { content: json!(names).to_string(), ..Reply::default() }];
        replies.extend((0..count).map(|_| Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() }));
        replies.push(report(json!([]), json!([])));
        let (tmp, mut session, seen) = committed_session(replies);
        for (i, name) in names.iter().enumerate() {
            let source = format!("{}\npub fn part{i}() {{}}\n", "// padding for complete scope\n".repeat(800));
            fs::write(tmp.path().join(name), source).unwrap();
        }
        for args in [
            vec!["add", "."],
            vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-qm", "scope"],
        ] {
            assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
        }
        let mut io = Recorder::default();
        let result = session.run("review", "Review the import/export process", &mut io, &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
        assert!(io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, view, .. }
            if title.starts_with("Diff(") && format!("{view:?}").contains(&format!("{} files cut", count - 1)))));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), count + 2, "scope, all file reviews, validated report");
        for name in &names {
            let reviews: Vec<_> = seen
                .iter()
                .filter(|r| {
                    r.messages.last().unwrap()["content"]
                        .as_str()
                        .is_some_and(|s| s.contains(&format!("review only `{name}`")))
                })
                .collect();
            assert_eq!(reviews.len(), 1, "{name} must be reviewed exactly once");
        }
        let delegated = io
            .events
            .iter()
            .find_map(|e| match e {
                Event::Delegated { units, .. } => Some(units),
                _ => None,
            })
            .unwrap();
        assert_eq!(delegated.iter().flat_map(|u| u.files.clone()).collect::<Vec<_>>(), names);
    }
}

#[test]
fn an_incomplete_file_review_cannot_become_a_clean_report() {
    for incomplete in [
        reasoning_only(),
        Reply { content: "Need: helper".into(), ..Reply::default() },
        Reply { content: "Outcome: done".into(), ..Reply::default() },
        Reply::default(),
    ] {
        let (tmp, mut session, _) = review_session(vec![incomplete; 4]);
        for name in ["a.rs", "b.rs", "c.rs"] {
            fs::write(tmp.path().join(name), "pub fn f() {}\n").unwrap();
        }
        let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
        assert_eq!(result.status, Status::Stuck, "{result:?}");
        assert!(result.reason.as_deref().is_some_and(|reason| !reason.is_empty()));
        assert!(result.answer.is_empty());
    }
}

#[test]
fn a_parent_review_requires_a_completed_report_from_every_child() {
    struct Children {
        results: Vec<kleene_core::events::RunResult>,
    }
    impl Io for Children {
        fn emit(&mut self, _: Event) {}
        fn answer(&mut self, _: u64) -> Answer {
            Answer::Results { results: self.results.clone() }
        }
        fn mode(&mut self) -> Mode {
            Mode::Ask
        }
    }
    let (_tmp, mut child, _) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let complete = child.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(complete.status, Status::Done);
    let mut failed = complete.clone();
    failed.status = Status::Stuck;
    failed.reason = Some("Review interrupted".into());
    failed.answer.clear();
    let mut absent = complete.clone();
    absent.answer.clear();
    for (results, expected) in [
        (vec![complete.clone(); 4], Status::Done),
        (vec![complete.clone(); 3], Status::Stuck),
        (vec![complete.clone(), complete.clone(), complete.clone(), failed], Status::Stuck),
        (vec![complete.clone(), complete.clone(), complete, absent], Status::Stuck),
    ] {
        let (tmp, mut session, seen) = review_session(vec![]);
        for name in ["a.rs", "b.rs", "c.rs"] {
            fs::write(tmp.path().join(name), "pub fn f() {}\n").unwrap();
        }
        let results_len = results.len();
        let result = session.run("review", "Review the changes", &mut Children { results }, &Interrupt::default());
        assert_eq!(result.status, expected, "{result:?}");
        // An incomplete review is never a completed one, but the files that
        // were reviewed keep their reports, with the others named.
        let partial = expected == Status::Stuck && results_len == 4;
        assert_eq!(result.answer.is_empty(), expected == Status::Stuck && !partial, "{result:?}");
        assert_eq!(result.answer.contains("Not reviewed"), partial);
        assert!(!partial || !result.answer.contains("Outcome: done"));
        assert!(seen.lock().unwrap().is_empty(), "child results must not restart the parent analysis");
    }
}

#[test]
fn a_review_answers_at_once_when_the_diff_is_enough() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 2, "the fast path: one review call and the report");
    assert!(seen.lock().unwrap()[0].tools.as_array().unwrap().is_empty());
}

#[test]
fn a_review_that_asks_for_code_gets_host_collected_evidence() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply {
            content: r#"Need: {"path":"price.rs","start":1,"end":1,"reason":"check return value"}"#.into(),
            ..Reply::default()
        },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert!(seen[1].tools.as_array().unwrap().is_empty(), "the model does not fetch evidence");
    let context = json!(seen[1].messages).to_string();
    assert!(context.contains("Resolved: price.rs:1-1@"));
    assert!(context.contains("pub fn price()"));
}

#[test]
fn a_followup_to_a_failed_review_gets_the_failure_in_history_and_cannot_run_tools() {
    let (tmp, mut session, seen) = review_session(vec![
        Reply {
            tool_calls: vec![call("route", "choose_flow", &json!({"flow": "review", "project": "current"}))],
            ..Reply::default()
        },
        reasoning_only(),
        reasoning_only(),
        Reply {
            tool_calls: vec![call("route", "choose_flow", &json!({"flow": "chat", "project": "current"}))],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("unexpected", "write", &json!({"path": "should-not-exist", "content": "bad"}))],
            ..Reply::default()
        },
    ]);
    let mut io = Recorder::default();
    let first = session.run("auto", "review changes", &mut io, &Interrupt::default());
    assert_eq!(first.status, Status::Stuck);
    io.events.clear();
    let followup = session.run("auto", "так и", &mut io, &Interrupt::default());
    assert_eq!(followup.status, Status::Stuck);
    assert_eq!(followup.stats.model_calls, 2);
    let seen = seen.lock().unwrap();
    assert!(seen[4].messages.iter().any(|m| m["content"].as_str().is_some_and(|s| s.contains("Outcome: stuck"))));
    assert!(seen[4].tools.as_array().unwrap().is_empty());
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted { title } if title != "Choose workflow")));
    assert!(!tmp.path().join("should-not-exist").exists());
}

#[test]
fn a_repeatedly_truncated_tool_call_cannot_change_files() {
    let tmp = tempfile::tempdir().unwrap();
    let reply = Reply {
        finish: Some("length".into()),
        tool_calls: vec![call("bad", "write", &json!({"path": "should-not-exist", "content": "bad"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "true", vec![reply.clone(), reply]);
    let result = session.run("chat", "write a file", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert_eq!(result.stats.model_calls, 2);
    assert!(!tmp.path().join("should-not-exist").exists());
}

#[test]
fn a_retracted_draft_is_not_published_or_saved_as_the_final_review() {
    let draft = "bug `price.rs:1` indexes out of bounds. Wait, the index is safe. Not a bug.\nSummary: false alarm";
    let (_tmp, mut session, _) =
        // (A draft that cites a line and is set aside whole is asked about once more: still none, it is none.)
        review_session(vec![
            Reply { content: draft.into(), ..Reply::default() },
            report(json!([]), json!([])),
            report(json!([]), json!([])),
        ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done);
    assert_eq!(result.stats.model_calls, 3, "the draft, the report, and the report reconsidered");
    assert_eq!(result.answer, "No confirmed findings.\n\nOutcome: done");
    assert!(result.summary.is_empty());
    assert!(!result.report().contains("false alarm"));
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::Answer { .. })).count(), 1);
    assert!(!io.events.iter().any(|e| matches!(e, Event::Answer {text} if text.contains("Not a bug"))));
}

#[test]
fn findings_without_real_lines_or_complete_fields_are_never_published() {
    for bad in [
        json!({"path":"price.rs","line":999,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":"pub fn price() -> u32 { 12 }"}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":"invented code"}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":"1 | invented code"}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"","fix":"Change price","evidence":"pub fn price() -> u32 { 12 }"}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":{"start":0,"end":1}}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":{"start":1,"end":6}}),
        json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":{"start":2,"end":2}}),
    ] {
        let (_tmp, mut session, _) = review_session(vec![
            Reply { content: "candidate price bug".into(), ..Reply::default() },
            report(json!([bad.clone()]), json!([])),
            report(json!([bad]), json!([])),
        ]);
        let mut io = Recorder::default();
        let result = session.run("review", "review changes", &mut io, &Interrupt::default());
        // A citation that does not hold is never published: the finding is dropped, the review still ends.
        assert_eq!(result.status, Status::Done, "{bad}: {result:?}");
        assert!(!result.answer.contains("Wrong price"), "{bad}: {}", result.answer);
        assert!(result.answer.contains("No confirmed findings."), "{bad}: {}", result.answer);
        assert_eq!(result.stats.model_calls, 3, "one report-repair attempt only");
    }
}

#[test]
fn missing_evidence_is_read_before_a_review_can_complete() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply { content: "Possible error; helper contract unknown.".into(), ..Reply::default() },
        report(json!([]), json!(["price.rs:1-1"])),
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 4);
    assert!(!result.answer.contains("Not verified"));
    assert!(seen.lock().unwrap()[2].tools.as_array().unwrap().is_empty());
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::Answer { .. })).count(), 1);
}

#[test]
fn a_broken_call_written_as_text_is_never_shown_and_is_asked_for_again() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("org.rs"), "pub fn export() {}\n").unwrap();
    let broken = r#"{"name"""search","args":{"query":"export"}}"#;
    let replies = vec![
        Reply { content: broken.into(), ..Reply::default() },
        Reply { tool_calls: vec![call("s", "search", &json!({"query":"export"}))], ..Reply::default() },
        Reply { content: "Export lives in org.rs.".into(), ..Reply::default() },
    ];
    let (mut session, seen) = session(tmp.path(), "true", replies);
    let mut io = Recorder::default();
    let result = session.run("chat", "how does export work", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let answers: Vec<_> = io
        .events
        .iter()
        .filter_map(|e| if let Event::Answer { text } = e { Some(text.clone()) } else { None })
        .collect();
    assert_eq!(answers, ["Export lives in org.rs."]);
    let seen = seen.lock().unwrap();
    assert!(seen[1].require_tool, "the broken call is asked for again through the API");
    assert!(json!(seen[1].messages).to_string().contains("could not be read"));
}

#[test]
fn work_uses_medium_to_plan_low_to_execute_and_high_after_a_failed_check() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("state.txt"), "broken\n").unwrap();
    let replies = vec![
        Reply { content: r#"[{"goal":"Fix state","files":["state.txt"]}]"#.into(), ..Reply::default() },
        Reply {
            tool_calls: vec![call("test", "shell", &json!({"command":"printf 'FAILED test_state\\n'; exit 1"}))],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("fix", "edit", &json!({"path":"state.txt","old":"broken","new":"fixed"}))],
            ..Reply::default()
        },
        Reply { content: "State fixed.".into(), ..Reply::default() },
    ];
    let (mut session, seen) = session(tmp.path(), "grep -q fixed state.txt", replies);
    let result = session.run("implement-stage", "Fix the state file", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(
        seen.lock().unwrap().iter().map(|r| r.effort).collect::<Vec<_>>(),
        [Effort::Medium, Effort::Low, Effort::High, Effort::Low]
    );
}

#[test]
fn a_source_checked_finding_is_rendered_once_without_the_draft() {
    let finding = json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"A purchase uses 12 instead of 10","fix":"Restore the intended price","evidence":"pub fn price() -> u32 { 12 }"});
    let (_tmp, mut session, _) = review_session(vec![
        Reply { content: "Unstructured candidate; ignore this draft.".into(), ..Reply::default() },
        report(json!([finding]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "review changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.answer.contains("**bug** `price.rs:1`"));
    assert!(result.answer.contains("Scenario:") && result.answer.contains("Fix:"));
    assert!(!result.answer.contains("Unstructured"));
    assert_eq!(io.events.iter().filter(|e| matches!(e, Event::Answer { .. })).count(), 1);
}

#[test]
fn unresolved_evidence_preserves_findings_without_claiming_completion() {
    let finding = json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"A purchase uses 12 instead of 10","fix":"Restore 10","evidence":"pub fn price() -> u32 { 12 }"});
    let (_tmp, mut session, _) = review_session(vec![
        Reply { content: "Price candidate and a helper to check.".into(), ..Reply::default() },
        report(json!([finding.clone()]), json!(["price.rs:1-1 (price helper)"])),
        Reply { content: "Still cannot establish the helper contract.".into(), ..Reply::default() },
        report(json!([finding]), json!(["price.rs:1-1 (price helper)"])),
    ]);
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert_eq!(result.stats.model_calls, 4);
    assert!(result.answer.contains("Wrong price") && result.answer.contains("Not verified"), "{}", result.answer);
}

#[test]
fn review_accepts_numbered_context_and_keeps_the_citation_inside_the_excerpt() {
    for evidence in [
        "1 | // Price for one item\n2 | pub fn price() -> u32 {\n3 |     12 | 0\n4 | }",
        "// Price for one item\npub fn price() -> u32 {\n    12 | 0\n}",
    ] {
        let finding = json!({"path":"price.rs","line":3,"problem":"Wrong price","scenario":"A purchase uses 12 instead of 10","fix":"Restore 10","evidence":evidence});
        let (tmp, mut session, _) = review_session(vec![
            Reply { content: "Price regression.".into(), ..Reply::default() },
            report(json!([finding]), json!([])),
        ]);
        fs::write(tmp.path().join("price.rs"), "// Price for one item\npub fn price() -> u32 {\n    12 | 0\n}\n")
            .unwrap();
        let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
        assert!(result.answer.contains("`price.rs:3`"), "the citation stays on the defective line");
        assert_eq!(result.stats.model_calls, 2, "no model repair for generated line-number formatting");
    }
}

#[test]
fn a_coding_task_keeps_all_its_tools_while_it_explores() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("state.txt"), "broken\n").unwrap();
    let mut replies =
        vec![Reply { content: r#"[{"goal":"Implement state","files":["state.txt"]}]"#.into(), ..Reply::default() }];
    for n in 1..=3 {
        replies.push(Reply {
            tool_calls: vec![call(&n.to_string(), "shell", &json!({"command":format!("python3 -c 'print({n})'")}))],
            ..Reply::default()
        });
    }
    replies.push(Reply {
        tool_calls: vec![call("edit", "edit", &json!({"path":"state.txt","old":"broken","new":"fixed"}))],
        ..Reply::default()
    });
    replies.push(Reply { content: "Implemented.".into(), ..Reply::default() });
    let (mut session, seen) = session(tmp.path(), "grep -q fixed state.txt", replies);
    let result = session.run(
        "implement-stage",
        "Implement the state in state.txt",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 6);
    assert!(seen[4].tools.to_string().contains("\"edit\""));
    assert!(seen[4].tools.to_string().contains("\"shell\""), "exploring never takes the shell away");
}

#[test]
fn the_fix_flow_edits_rechecks_and_ends_done() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "state = broken\n").unwrap();
    let edit = Reply {
        content: "Summary: the state was broken.".into(),
        tool_calls: vec![call("1", "edit", &json!({"path": "a.txt", "old": "broken", "new": "fixed"}))],
        ..Reply::default()
    };
    let (mut session, _) = session(tmp.path(), "grep -q fixed a.txt || (echo 'FAIL a.txt'; exit 1)", vec![edit]);
    let mut io = Recorder::default();
    let result = session.run("repair", "Fix it.", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 1);
    assert_eq!(result.files_changed, ["a.txt"]);
    assert_eq!(result.summary, "the state was broken.");
    assert!(result.report().ends_with("Outcome: done"));
    let logs: Vec<_> = fs::read_dir(tmp.path().join(".kleene/runs")).unwrap().collect();
    assert_eq!(logs.len(), 1);
    let kept: Vec<_> = fs::read_dir(tmp.path().join(".kleene/trajectories")).unwrap().flatten().collect();
    let trajectory: serde_json::Value = serde_json::from_str(&fs::read_to_string(kept[0].path()).unwrap()).unwrap();
    assert_eq!(trajectory["flow"], "fix");
    assert_eq!(trajectory["checked"], true);
    assert!(trajectory["messages"].as_array().unwrap().iter().any(|m| m["role"] == "assistant"));
}

#[test]
fn an_edit_that_breaks_the_build_is_rolled_back_and_effort_rises() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "FAIL one\n").unwrap();
    let worse = Reply {
        tool_calls: vec![call(
            "1",
            "edit",
            &json!({"path": "a.txt", "old": "FAIL one", "new": "error[E0308]: broken"}),
        )],
        ..Reply::default()
    };
    let better = Reply {
        tool_calls: vec![call("2", "edit", &json!({"path": "a.txt", "old": "FAIL one", "new": "ok"}))],
        ..Reply::default()
    };
    let (mut session, seen) = session(tmp.path(), "cat a.txt; ! grep -qE 'FAIL|error' a.txt", vec![worse, better]);
    let mut io = Recorder::default();
    let result = session.run("repair", "Fix it.", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, .. } if title == "Rollback")));
    let efforts: Vec<Effort> = seen.lock().unwrap().iter().map(|r| r.effort).collect();
    assert_eq!(efforts, [Effort::Low, Effort::High]);
}

#[test]
fn a_repeated_call_is_a_loop_and_the_fix_flow_gives_up() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "x\n").unwrap();
    let read =
        || Reply { tool_calls: vec![call("r", "read", &json!({"path": "a.txt", "start": 1}))], ..Reply::default() };
    let (mut session, _) = session(tmp.path(), "false", (0..8).map(|_| read()).collect());
    let result = session.run("repair", "Fix it.", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert!(result.stats.model_calls <= 6, "{result:?}");
}

#[test]
fn the_chat_flow_keeps_its_conversation_between_messages() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("notes.md"), "hello\n").unwrap();
    let read = Reply { tool_calls: vec![call("1", "read", &json!({"path": "notes.md"}))], ..Reply::default() };
    let answer = Reply { content: "It says hello.".into(), ..Reply::default() };
    let again = Reply { content: "Still hello.".into(), ..Reply::default() };
    let (mut session, seen) = session(tmp.path(), "true", vec![read, answer, again]);
    let mut io = Recorder::default();
    let first = session.run("chat", "What is in notes.md?", &mut io, &Interrupt::default());
    assert_eq!(first.status, Status::Done);
    assert_eq!(first.stats.model_calls, 2);
    session.run("chat", "And now?", &mut io, &Interrupt::default());
    let sizes: Vec<usize> = seen.lock().unwrap().iter().map(|r| r.messages.len()).collect();
    assert_eq!(sizes, [3, 5, 7], "history grows by appending; exactly one request-local step contract is added");
    assert!(io.events.iter().any(|e| matches!(e, Event::Answer { text } if text == "It says hello.")));
}

#[test]
fn rewind_restores_the_files_a_turn_changed_and_the_conversation() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "one\n").unwrap();
    fs::write(tmp.path().join("other.txt"), "untouched\n").unwrap();
    let edit = Reply {
        tool_calls: vec![call("1", "edit", &json!({"path": "a.txt", "old": "one", "new": "two"}))],
        ..Reply::default()
    };
    let done = Reply { content: "Changed.".into(), ..Reply::default() };
    let (mut session, _) = session(tmp.path(), "true", vec![edit, done]);
    let mut io = Recorder::default();
    let interrupt = Interrupt::default();
    session.run("chat", "Change a.txt", &mut io, &interrupt);
    fs::write(tmp.path().join("other.txt"), "changed by the person\n").unwrap();
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "two\n");
    session.handle(kleene_core::Command::Rewind { turn: Some(1), code: true, chat: true }, &mut io, &interrupt);
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "one\n");
    assert_eq!(fs::read_to_string(tmp.path().join("other.txt")).unwrap(), "changed by the person\n");
    assert!(
        io.events.iter().any(
            |e| matches!(e, Event::Note { text, .. } if text.starts_with("Back to before turn 1: restored a.txt"))
        )
    );
}

/// Answers no to every question.
#[derive(Default)]
struct Denier;

impl Io for Denier {
    fn emit(&mut self, _: Event) {}
    fn answer(&mut self, _: u64) -> Answer {
        Answer::No { say: None }
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
}

#[test]
fn sampled_edits_the_person_did_not_allow_never_touch_the_project_nor_run_its_check() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "state = broken\n").unwrap();
    let edit = |id: &str| Reply {
        tool_calls: vec![call(id, "edit", &json!({"path": "a.txt", "old": "broken", "new": "fixed"}))],
        ..Reply::default()
    };
    // The check leaves a marker whenever it runs on the edited file.
    let check = "grep -q fixed a.txt && touch marker; grep -q fixed a.txt";
    let seen = Arc::new(Mutex::new(Vec::new()));
    let replies = (1..=6).map(|i| edit(&i.to_string())).collect();
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen: Arc::clone(&seen) });
    let mut config = config(tmp.path(), check);
    config.samples = None;
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("repair", "Fix it.", &mut Denier, &Interrupt::default());
    assert_ne!(result.status, Status::Done);
    assert!(seen.lock().unwrap().len() >= 2, "the fix flow got to its sampled calls");
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "state = broken\n");
    assert!(!tmp.path().join("marker").exists(), "a sampled edit was checked in the project");
}

#[test]
fn a_check_that_passed_before_an_edit_does_not_let_the_edit_end_done_unchecked() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "good\n").unwrap();
    let check = "test -f a.txt && grep -q good a.txt";
    let replies = vec![
        Reply { tool_calls: vec![call("1", "shell", &json!({"command": check}))], ..Reply::default() },
        Reply {
            tool_calls: vec![call("2", "edit", &json!({"path": "a.txt", "old": "good", "new": "bad"}))],
            ..Reply::default()
        },
        Reply { content: "Changed it.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), check, replies);
    let mut io = Recorder::default();
    let result = session.run("chat", "Change a.txt to say bad.", &mut io, &Interrupt::default());
    let edited = io.events.iter().position(|e| matches!(e, Event::ToolFinished { title, .. } if title.starts_with("Update") || title.starts_with("Edit"))).expect("the edit ran");
    let checked_after = io.events[edited..]
        .iter()
        .any(|e| matches!(e, Event::ToolFinished { title, .. } if title.starts_with("Check(")));
    assert!(checked_after, "the check ran again after the edit");
    assert_ne!(result.status, Status::Done, "{result:?}");
}

/// Says yes to everything, in a mode of the test's choosing.
struct InMode {
    mode: Mode,
    events: Vec<Event>,
}

impl Io for InMode {
    fn emit(&mut self, event: Event) {
        self.events.push(event);
    }
    fn answer(&mut self, _: u64) -> Answer {
        Answer::Yes
    }
    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// An index that knows one function: `double` in `src/lib.py`.
struct OneFunction;

impl CodeIndex for OneFunction {
    fn symbol(&self, name: &str) -> Vec<Hit> {
        if name != "double" {
            return Vec::new();
        }
        vec![Hit { path: "src/lib.py".into(), line: 1, kind: Some("function".into()), text: "def double(x):".into() }]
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

/// Runs a test-writing chat turn; what the mutants step said.
fn write_tests_for_double(protect: &[&str], mode: Mode) -> (tempfile::TempDir, Vec<String>) {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("src")).unwrap();
    fs::write(tmp.path().join("src/lib.py"), "def double(x):\n    return x + x\n").unwrap();
    // The check leaves a marker in the folder it runs in whenever it sees a mutant.
    let check = "grep -q 'x - x' src/lib.py && touch mutant-checked; true";
    let write = Reply {
        tool_calls: vec![call("1", "write", &json!({"path": "tests/test_double.py", "content": "assert True\n"}))],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(vec![write]), seen });
    let mut config = config(tmp.path(), check);
    config.protect = protect.iter().map(|p| (*p).to_string()).collect();
    let mut session = Session::with_parts(config, model, Arc::new(OneFunction), Vec::new());
    let mut io = InMode { mode, events: Vec::new() };
    let result =
        session.run("chat", "Write tests for `double` in tests/test_double.py.", &mut io, &Interrupt::default());
    let titles: Vec<String> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ToolFinished { title, .. } | Event::StateEntered { state: title } => Some(title.clone()),
            _ => None,
        })
        .collect();
    assert!(titles.iter().any(|t| t == "Mutants"), "{titles:?} {result:?}");
    let said: Vec<String> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ToolFinished { title, view, .. } if title == "Mutants" => Some(format!("{view:?}")),
            _ => None,
        })
        .collect();
    eprintln!("MUTANTS {said:?}");
    assert!(tmp.path().join("tests/test_double.py").exists(), "the test was written");
    let said = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ToolFinished { title, view, .. } if title == "Mutants" => Some(format!("{view:?}")),
            _ => None,
        })
        .collect();
    (tmp, said)
}

#[test]
fn mutants_never_touch_a_protected_file_nor_run_the_check_in_the_project() {
    let (tmp, said) = write_tests_for_double(&["src/*"], Mode::Auto);
    assert!(said[0].contains("0 of 0"), "{said:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("src/lib.py")).unwrap(), "def double(x):\n    return x + x\n");
    assert!(!tmp.path().join("mutant-checked").exists(), "a mutant was checked in the project");
    // Edits need a yes: no mutant either.
    let (_, said) = write_tests_for_double(&[], Mode::Ask);
    assert!(said[0].contains("0 of 0"), "{said:?}");
    // Allowed, the mutant is tried — in a copy, not here.
    let (tmp, said) = write_tests_for_double(&[], Mode::Auto);
    assert!(said[0].contains("0 of 1"), "{said:?}");
    assert_eq!(fs::read_to_string(tmp.path().join("src/lib.py")).unwrap(), "def double(x):\n    return x + x\n");
    assert!(!tmp.path().join("mutant-checked").exists(), "a mutant was checked in the project");
}

#[test]
fn a_command_that_only_looks_like_a_check_does_not_stand_in_for_it() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "good\n").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call("1", "edit", &json!({"path": "a.txt", "old": "good", "new": "bad"}))],
            ..Reply::default()
        },
        Reply { tool_calls: vec![call("2", "shell", &json!({"command": "echo test"}))], ..Reply::default() },
        Reply { content: "Changed it.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), "grep -q good a.txt", replies);
    let mut io = Recorder::default();
    let result = session.run("chat", "Change a.txt to say bad.", &mut io, &Interrupt::default());
    assert!(
        io.events.iter().any(|e| matches!(e, Event::ToolFinished { title, .. } if title.starts_with("Check("))),
        "the configured check ran"
    );
    assert_ne!(result.status, Status::Done, "{result:?}");
}

#[test]
fn a_command_that_changes_a_protected_file_is_undone() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("src")).unwrap();
    fs::write(tmp.path().join("src/a.txt"), "kept\n").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call(
                "1",
                "shell",
                &json!({"command": "echo changed > src/a.txt; echo more > src/b.txt"}),
            )],
            ..Reply::default()
        },
        Reply { content: "Done.".into(), ..Reply::default() },
    ];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen });
    let mut config = config(tmp.path(), "true");
    config.protect = vec!["src/*".into()];
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let mut io = InMode { mode: Mode::Auto, events: Vec::new() };
    session.run("chat", "Look at src.", &mut io, &Interrupt::default());
    assert_eq!(fs::read_to_string(tmp.path().join("src/a.txt")).unwrap(), "kept\n", "a protected file is put back");
    assert!(!tmp.path().join("src/b.txt").exists(), "a file it created where nothing may change is removed");
}

#[test]
fn an_operation_keeps_its_shell_however_long_it_looks_around() {
    let tmp = tempfile::tempdir().unwrap();
    let shell = |id: &str, command: &str| Reply {
        tool_calls: vec![call(id, "shell", &json!({"command": command}))],
        ..Reply::default()
    };
    let replies = vec![
        shell("1", "git status"),
        shell("2", "git log --oneline -3"),
        shell("3", "git branch -a"),
        shell("4", "git log --oneline -1 origin/main"),
        shell("5", "touch merged"),
        Reply { content: "Up to date with main.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), "true", replies);
    let mut io = Recorder::default();
    let result = session.run("chat", "обнови проект до последнего main", &mut io, &Interrupt::default());
    assert!(
        tmp.path().join("merged").exists(),
        "the command ran: {:?}",
        io.events
            .iter()
            .filter_map(|e| match e {
                Event::ToolFinished { title, view, .. } => Some(format!("{title} {view:?}")),
                _ => None,
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
}

#[test]
fn ignoring_a_folder_and_discarding_the_rest_is_one_turn_and_the_discard_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git").args(args).current_dir(tmp.path()).output().unwrap();
    };
    fs::write(tmp.path().join(".gitignore"), "target\n").unwrap();
    fs::write(tmp.path().join("a.txt"), "kept\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "start"]);
    fs::write(tmp.path().join("a.txt"), "changed\n").unwrap();
    let replies = vec![
        Reply {
            tool_calls: vec![call(
                "1",
                "edit",
                &json!({"path": ".gitignore", "old": "target\n", "new": "target\n.tool/\n"}),
            )],
            ..Reply::default()
        },
        Reply {
            tool_calls: vec![call("2", "shell", &json!({"command": "git checkout -- a.txt"}))],
            ..Reply::default()
        },
        Reply { content: "Ignored .tool/ and discarded the change to a.txt.".into(), ..Reply::default() },
    ];
    let (mut session, _) = session(tmp.path(), "true", replies);
    let mut io = Recorder::default();
    let result =
        session.run("chat", "add .tool/ to .gitignore and discard the other changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(fs::read_to_string(tmp.path().join(".gitignore")).unwrap(), "target\n.tool/\n");
    assert_eq!(fs::read_to_string(tmp.path().join("a.txt")).unwrap(), "kept\n");
    assert!(
        io.events.iter().any(|e| matches!(e, Event::PermissionAsked { title, .. } if title.contains("git checkout"))),
        "discarding was asked in ask mode"
    );
}

#[test]
fn every_sampled_answer_is_counted_with_its_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "state = broken\n").unwrap();
    let edit = |id: &str, new: &str| Reply {
        tool_calls: vec![call(id, "edit", &json!({"path": "a.txt", "old": "broken", "new": new}))],
        usage: Some(kleene_core::model::Usage { estimated: false, prompt: 100, completion: 10, cached: Some(50) }),
        ..Reply::default()
    };
    // The first edit misses; the second call samples three answers.
    let replies = vec![edit("1", "still broken"), edit("2", "fixed"), edit("3", "fixed"), edit("4", "fixed")];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen });
    let mut config = config(tmp.path(), "grep -q 'state = fixed' a.txt || (echo 'FAIL a.txt'; exit 1)");
    config.samples = Some(3);
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let mut io = InMode { mode: Mode::Auto, events: Vec::new() };
    let result = session.run("repair", "Fix it.", &mut io, &Interrupt::default());
    let usages: Vec<u64> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ModelUsage { prompt, .. } => Some(*prompt),
            _ => None,
        })
        .collect();
    assert_eq!(usages.len() as u32, result.stats.model_calls, "one usage per model call: {result:?}");
    assert!(result.stats.model_calls >= 4, "{result:?}");
    assert_eq!(result.stats.tokens_sent, usages.iter().sum::<u64>(), "every answer's tokens are counted");
    assert!(usages.iter().filter(|p| **p == 100).count() >= 4, "the sampled answers' usage: {usages:?}");
}

#[test]
fn only_a_run_its_check_passed_after_the_last_change_is_kept_for_training() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "old\n").unwrap();
    let edit = Reply {
        tool_calls: vec![call("1", "edit", &json!({"path": "a.txt", "old": "old", "new": "new"}))],
        ..Reply::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted {
        replies: Mutex::new(vec![edit, Reply { content: "Done.".into(), ..Reply::default() }]),
        seen,
    });
    let mut config = config(tmp.path(), "true");
    config.check = None;
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result = session.run("chat", "Change a.txt to say new.", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done);
    assert!(!tmp.path().join(".kleene/trajectories").exists(), "nothing checked it: not kept");
}

#[test]
fn answers_are_sampled_only_after_an_edit_that_applied_and_failed() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("a.txt"), "state = broken\n").unwrap();
    let replies = vec![
        Reply { tool_calls: vec![call("1", "read", &json!({"path": "a.txt"}))], ..Reply::default() },
        Reply {
            tool_calls: vec![call("2", "edit", &json!({"path": "a.txt", "old": "broken", "new": "fixed"}))],
            ..Reply::default()
        },
    ];
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Box::new(Scripted { replies: Mutex::new(replies), seen });
    let mut config = config(tmp.path(), "grep -q 'state = fixed' a.txt || (echo 'FAIL a.txt'; exit 1)");
    config.samples = Some(3);
    let mut session = Session::with_parts(config, model, Arc::new(NoIndex), Vec::new());
    let result =
        session.run("repair", "Fix it.", &mut InMode { mode: Mode::Auto, events: Vec::new() }, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 2, "a read is no failed edit: nothing sampled");
}

#[test]
fn shell_source_changes_count_as_progress_and_require_an_independent_check() {
    for suffix in ["", "; exit 1"] {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("state.txt"), "broken\n").unwrap();
        let (mut session, seen) = session(
            tmp.path(),
            "grep -q fixed state.txt",
            vec![
                Reply { content: r#"[{"goal":"Implement state","files":["state.txt"]}]"#.into(), ..Reply::default() },
                Reply {
                    tool_calls: vec![call(
                        "shell-write",
                        "shell",
                        &json!({"command":format!("printf 'fixed\\n' > state.txt{suffix}")}),
                    )],
                    ..Reply::default()
                },
                Reply { content: "Implemented.".into(), ..Reply::default() },
            ],
        );
        let mut io = Recorder::default();
        let result = session.run("implement-stage", "Implement state.txt", &mut io, &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
        assert_eq!(result.files_changed, ["state.txt"]);
        assert_eq!(seen.lock().unwrap().len(), 3, "no forced re-edit after a real shell write");
        assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "verify")));
    }
}

#[test]
fn classified_changes_cannot_finish_with_a_plan_when_the_request_mentions_running_tests() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(
        tmp.path(),
        "test -f test_duration.py",
        vec![
            Reply {
                tool_calls: vec![call(
                    "route",
                    "choose_flow",
                    &json!({"flow":"implement","project":"current","intent":"change"}),
                )],
                ..Reply::default()
            },
            Reply { content: r#"[{"goal":"Write tests","files":["test_duration.py"]}]"#.into(), ..Reply::default() },
            Reply { content: "Plan: write tests then run them.".into(), ..Reply::default() },
            Reply {
                tool_calls: vec![call(
                    "write",
                    "write",
                    &json!({"path":"test_duration.py","content":"def test_duration(): pass\n"}),
                )],
                ..Reply::default()
            },
            Reply { content: "Tests added.".into(), ..Reply::default() },
            Reply {
                tool_calls: vec![call("self-review", "report_findings", &json!({"findings":[]}))],
                ..Reply::default()
            },
        ],
    );
    let result = session.run(
        "auto",
        "Write tests. The tests run with python unittest.",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.files_changed, ["test_duration.py"]);
    assert!(tmp.path().join("test_duration.py").is_file());
}

#[test]
fn a_correct_review_candidate_with_a_citation_outside_the_diff_is_repaired() {
    let bad = json!({"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Returns 12 instead of 10","fix":"Restore 10","evidence":"// unchanged heading"});
    let good = json!({"path":"price.rs","line":12,"problem":"Wrong price","scenario":"Returns 12 instead of 10","fix":"Restore 10","evidence":"pub fn price() -> u32 { 12 }"});
    let (tmp, mut session, seen) = review_session(vec![
        Reply { content: "Wrong price at price.rs:12.".into(), ..Reply::default() },
        report(json!([bad]), json!([])),
        report(json!([good]), json!([])),
    ]);
    let prefix = format!("// unchanged heading\n{}", "// spacer\n".repeat(10));
    fs::write(tmp.path().join("price.rs"), format!("{prefix}pub fn price() -> u32 {{ 10 }}\n")).unwrap();
    for args in [
        vec!["add", "price.rs"],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "base",
        ],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    }
    fs::write(tmp.path().join("price.rs"), format!("{prefix}pub fn price() -> u32 {{ 12 }}\n")).unwrap();
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.answer.contains("`price.rs:12`"));
    assert!(
        seen.lock().unwrap()[2]
            .messages
            .iter()
            .any(|m| m["content"].as_str().is_some_and(|s| s.contains("outside the assigned diff")))
    );
}

#[test]
fn a_longer_exact_source_excerpt_is_accepted_without_another_model_call() {
    let source = format!("{}pub fn price() -> u32 {{ 12 }}\n", "// context\n".repeat(9));
    let finding = json!({"path":"price.rs","line":10,"problem":"Wrong price","scenario":"Returns 12 instead of 10","fix":"Restore 10","evidence":source});
    let (tmp, mut session, _) = review_session(vec![
        Reply { content: "Wrong price.".into(), ..Reply::default() },
        report(json!([finding]), json!([])),
    ]);
    fs::write(tmp.path().join("price.rs"), &source).unwrap();
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 2);
    assert!(result.answer.contains("`price.rs:10`"));
}

#[test]
fn report_validation_cannot_invent_a_candidate_after_a_completed_empty_draft() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(
            json!([{"path":"price.rs","line":1,"problem":"Invented","scenario":"Invented","fix":"Invented","evidence":"pub fn price() -> u32 { 12 }"}]),
            json!(["unrelated.rs"]),
        ),
        report(json!([]), json!([])),
    ]);
    let mut io = Recorder::default();
    let result = session.run("review", "Review changes", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.answer, "No confirmed findings.\n\nOutcome: done");
    assert_eq!(result.stats.model_calls, 3);
    assert!(!io.events.iter().any(|e| matches!(e, Event::ToolStarted {title} if title.starts_with("Fetch("))));
    assert!(
        seen.lock().unwrap()[2].messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("explicitly contains no candidates")
    );
}

#[test]
fn a_report_can_reference_source_lines_without_copying_quoted_code_into_json() {
    let (tmp, mut session, _) = review_session(vec![
        Reply { content: "bug price.rs:1 incorrect value".into(), ..Reply::default() },
        report(
            json!([{"path":"price.rs","line":1,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":{"start":1,"end":1}}]),
            json!([]),
        ),
    ]);
    fs::write(tmp.path().join("price.rs"), r#"pub fn price() -> u32 { 12 } // "quoted" \path"#).unwrap();
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(result.answer.contains("`price.rs:1`"));
}

#[test]
fn a_longer_source_range_is_checked_before_its_citation_is_shortened() {
    // A real reviewer may cite the whole conditional, rather than five lines.
    for (end, kept) in [(14, true), (61, false)] {
        let proposal = json!([{"path":"price.rs","line":8,"problem":"Wrong price","scenario":"Purchase","fix":"Change price","evidence":{"start":1,"end":end}}]);
        let (tmp, mut session, _) = review_session(vec![
            Reply { content: "bug price.rs:8 incorrect price".into(), ..Reply::default() },
            report(proposal.clone(), json!([])),
            report(proposal, json!([])),
        ]);
        let mut source = String::new();
        for n in 1..=61 {
            use std::fmt::Write as _;
            writeln!(source, "// source line {n}").unwrap();
        }
        fs::write(tmp.path().join("price.rs"), source).unwrap();
        let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
        assert_eq!(result.status, Status::Done, "{result:?}");
        assert_eq!(result.answer.contains("`price.rs:8`"), kept, "{}", result.answer);
        if kept {
            assert_eq!(result.stats.model_calls, 2);
        }
    }
}

#[test]
fn a_large_change_is_reviewed_a_file_at_a_time() {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    };
    git(&["init", "-q"]);
    let names = ["a.rs", "b.rs", "c.rs", "d.rs"];
    for name in names {
        fs::write(tmp.path().join(name), "pub fn f() -> u32 { 1 }\n").unwrap();
    }
    git(&["add", "."]);
    git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "base"]);
    for name in names {
        fs::write(tmp.path().join(name), "pub fn f() -> u32 { 2 }\n").unwrap();
    }
    let mut replies: Vec<Reply> =
        names.iter().map(|_| Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() }).collect();
    replies.insert(0, Reply { content: r#"{"changes_only":true}"#.into(), ..Reply::default() });
    replies.push(report(json!([]), json!([])));
    let (mut session, seen) = session(tmp.path(), "true", replies);
    let result = session.run("review", "Review the changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 6, "one review per file, then the report");
    let seen = seen.lock().unwrap();
    for name in names {
        let focused = seen[1..5]
            .iter()
            .filter(|r| {
                r.messages.last().unwrap()["content"].as_str().unwrap().contains(&format!("review only `{name}`"))
            })
            .count();
        assert_eq!(focused, 1, "{name} has its own review");
    }
    assert!(seen[1..5].iter().all(|r| r.tools.as_array().unwrap().is_empty()));
}

#[test]
fn a_tool_call_written_as_text_runs_and_is_not_shown_as_an_answer() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply { content: r#"{"name":"read","args":{"path":"price.rs"}}"#.into(), ..Reply::default() },
        Reply { content: "It returns 12.".into(), ..Reply::default() },
    ]);
    let mut io = Recorder::default();
    let result = session.run("chat", "What does price return?", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let answers: Vec<_> = io
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Answer { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(answers, ["It returns 12."]);
    assert!(json!(seen.lock().unwrap()[1].messages).to_string().contains("pub fn price()"));
}

#[test]
fn read_calls_with_end_as_a_count_continue_without_a_model_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let path = "server/src/api/team.rs";
    fs::create_dir_all(tmp.path().join("server/src/api")).unwrap();
    fs::write(tmp.path().join(path), (1..=966).map(|n| format!("// source line {n}")).collect::<Vec<_>>().join("\n"))
        .unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![
            Reply {
                tool_calls: vec![
                    call("first", "read", &json!({"path":path,"start":190,"end":80})),
                    call("second", "read", &json!({"path":path,"start":330,"end":120})),
                ],
                ..Reply::default()
            },
            Reply { content: "The requested endpoints were inspected.".into(), ..Reply::default() },
        ],
    );
    let mut io = Recorder::default();
    let result = session.run("chat", "Inspect the team endpoints", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 2);
    let reads: Vec<_> = io
        .events
        .iter()
        .filter_map(|event| match event {
            Event::ToolFinished { title, ok, view } if title.starts_with("Read(") => Some((*ok, format!("{view:?}"))),
            _ => None,
        })
        .collect();
    assert_eq!(reads.len(), 2);
    assert!(reads[0].0 && reads[0].1.contains("190–269"));
    assert!(reads[1].0 && reads[1].1.contains("330–449"));
    let seen = seen.lock().unwrap();
    let schema = seen[0].tools.as_array().unwrap().iter().find(|tool| tool["function"]["name"] == "read").unwrap();
    assert_eq!(schema["function"]["parameters"]["properties"]["count"]["minimum"], 1);
    for id in ["first", "second"] {
        let output =
            seen[1].messages.iter().find(|message| message["role"] == "tool" && message["tool_call_id"] == id).unwrap();
        assert!(output["content"].as_str().unwrap().contains("interpreted as a line count"));
    }
}

#[test]
fn scope_discovery_hands_off_after_overlapping_reads_stop_adding_evidence() {
    struct Repeats {
        calls: Mutex<usize>,
    }
    impl Model for Repeats {
        fn name(&self) -> &'static str {
            "repeating-reader"
        }
        fn complete(
            &self,
            request: &Request<'_>,
            _: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            let ranges = [(1, 200), (201, 400), (401, 563), (108, 297), (350, 469), (120, 199)];
            if *calls <= ranges.len() {
                let (start, end) = ranges[*calls - 1];
                assert!(request.tools.as_array().unwrap().iter().any(|t| t["function"]["name"] == "read"));
                return Ok(Reply {
                    tool_calls: vec![call(
                        &calls.to_string(),
                        "read",
                        &json!({"path":"setup.rs","start":start,"end":end}),
                    )],
                    ..Reply::default()
                });
            }
            if *calls == 7 {
                assert!(request.tools.as_array().unwrap().is_empty(), "discovery must yield to scope selection");
                return Ok(Reply { content: "[\"setup.rs\"]".into(), ..Reply::default() });
            }
            if *calls == 8 {
                return Ok(Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() });
            }
            assert_eq!(*calls, 9, "no repeated discovery after the scope is resolved");
            Ok(report(json!([]), json!([])))
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("setup.rs"), (1..=563).map(|n| format!("// line {n}")).collect::<Vec<_>>().join("\n"))
        .unwrap();
    let mut cfg = config(tmp.path(), "true");
    cfg.budget.result_chars = 20000;
    cfg.budget.result_lines = 250;
    let mut session = Session::with_parts(cfg, Box::new(Repeats { calls: Mutex::new(0) }), Arc::new(NoIndex), vec![]);
    let mut io = Recorder::default();
    let result = session.run("review", "Review the import/export process", &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert_eq!(result.stats.model_calls, 9);
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "scope_now")));
}

#[test]
fn repeated_resolved_evidence_stops_without_a_read_loop() {
    let (_tmp, mut session, seen) = review_session(vec![
        Reply { content: "Need: price.rs:1-1".into(), ..Reply::default() },
        Reply {
            content: r#"Need: {"path":"price.rs","start":1,"end":1,"reason":"a differently worded premise"}"#.into(),
            ..Reply::default()
        },
    ]);
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck, "{result:?}");
    assert!(result.reason.unwrap().contains("No evidence progress"));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for request in seen.iter() {
        assert!(request.tools.as_array().unwrap().is_empty());
        let instruction = request.messages.last().unwrap()["content"].as_str().unwrap();
        assert!(instruction.starts_with("Current workflow step: review/analyze"));
        assert_eq!(
            request
                .messages
                .iter()
                .filter(|m| m["content"].as_str().is_some_and(|s| s.starts_with("Current workflow step:")))
                .count(),
            1
        );
    }
}

#[test]
fn a_cancelled_model_transport_is_cancelled_not_failed() {
    struct Cancel;
    impl Model for Cancel {
        fn name(&self) -> &'static str {
            "cancel"
        }
        fn complete(
            &self,
            _: &Request<'_>,
            interrupt: &Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
            interrupt.raise();
            Err(ModelError::Stream("connection interrupted".into()))
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut session = Session::with_parts(config(tmp.path(), "true"), Box::new(Cancel), Arc::new(NoIndex), vec![]);
    let result = session.run("chat", "Explain this", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Cancelled);
}

#[test]
fn a_large_child_with_an_empty_index_receives_complete_source_before_analysis() {
    let (tmp, mut session, seen) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    let source = format!(
        "{}pub fn last_definition() -> u32 {{ 42 }}\n",
        "// enough source to exceed the selected diff budget\n".repeat(1354)
    );
    fs::write(tmp.path().join("price.rs"), source).unwrap();
    let unit = kleene_core::split::Unit {
        name: "large review".into(),
        flow: "review".into(),
        task: "Review price.rs".into(),
        files: vec!["price.rs".into()],
        access: kleene_core::split::Access::Read,
        ..Default::default()
    };
    let mut io = Recorder::default();
    let result = session.run_unit(&unit, &mut io, &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let input = json!(seen[0].messages).to_string();
    assert!(input.contains("1355 | pub fn last_definition()"), "actual source, not an outline");
    assert!(io.events.iter().any(|e| matches!(e, Event::StateEntered { state } if state == "collect_context")));
}

#[test]
fn an_unresolved_path_is_said_once_and_stops_the_review_when_asked_again() {
    let need = || Reply {
        content: r#"Need: {"path":"missing.rs","start":1,"end":10,"reason":"verify rollback"}"#.into(),
        ..Reply::default()
    };
    let (_tmp, mut session, seen) = review_session(vec![need(), need()]);
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Stuck);
    assert!(result.reason.unwrap().contains("missing.rs"));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(json!(seen[1].messages).to_string().contains("Unresolved: "), "the model is told what was not found");
}

#[test]
fn an_empty_index_resolves_a_named_definition_from_tracked_source() {
    let (tmp, mut session, seen) = review_session(vec![
        Reply { content: r#"Need: {"symbol":"rollback","reason":"verify atomicity"}"#.into(), ..Reply::default() },
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    fs::write(tmp.path().join("transaction.rs"), "pub fn rollback() { undo(); }\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "transaction.rs"])
            .current_dir(tmp.path())
            .status()
            .unwrap()
            .success()
    );
    let result = session.run("review", "Review changes", &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    assert!(json!(seen.lock().unwrap()[1].messages).to_string().contains("Resolved: transaction.rs:1-1@"));
}

#[test]
fn http_route_registration_is_collected_across_client_server_layers() {
    let (tmp, mut session, seen) = review_session(vec![
        Reply { content: "No findings.\nOutcome: done".into(), ..Reply::default() },
        report(json!([]), json!([])),
    ]);
    fs::write(tmp.path().join("price.rs"), "pub fn export() { get(\"/api/organizations/{organization}/setup\"); }\n")
        .unwrap();
    fs::write(tmp.path().join("routes.rs"), "fn routes() { router.route(\"{O}/setup\", get(export_setup)); }\nfn export_setup() { export_with_permissions(); }\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "routes.rs"])
            .current_dir(tmp.path())
            .status()
            .unwrap()
            .success()
    );
    let unit = kleene_core::split::Unit {
        name: "client review".into(),
        flow: "review".into(),
        task: "Review price.rs".into(),
        files: vec!["price.rs".into()],
        access: kleene_core::split::Access::Read,
        ..Default::default()
    };
    let result = session.run_unit(&unit, &mut Recorder::default(), &Interrupt::default());
    assert_eq!(result.status, Status::Done, "{result:?}");
    let input = json!(seen.lock().unwrap()[0].messages).to_string();
    assert!(input.contains("Review source routes.rs:1-2 revision"));
    assert!(input.contains("export_with_permissions"));
}

#[test]
fn reviewing_a_component_supplies_its_caller_http_route_and_nested_python_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    for (path, source) in [
        ("frontend/OrderList.tsx", "export function OrderList() { return null; }\n"),
        ("frontend/App.tsx", "import { OrderList } from './OrderList';\nimport { orders } from './api';\n"),
        ("frontend/api.ts", "export const orders = () => fetch('/api/orders');\n"),
        ("backend/orderdesk/api/routes.py", "from orderdesk.domain.pricing import total\nROUTE = '/api/orders'\n"),
        ("backend/orderdesk/domain/pricing.py", "def total(price, quantity):\n    return price * quantity\n"),
    ] {
        let full = tmp.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, source).unwrap();
    }
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "baseline",
        ],
    ] {
        assert!(std::process::Command::new("git").args(args).current_dir(tmp.path()).status().unwrap().success());
    }
    fs::write(tmp.path().join("frontend/OrderList.tsx"), "export function OrderList() { return 'Orders'; }\n").unwrap();
    let (mut session, seen) = session(
        tmp.path(),
        "true",
        vec![Reply {
            tool_calls: vec![call("report", "report_findings", &json!({"findings":[]}))],
            ..Reply::default()
        }],
    );
    let result = session.run(
        "self-review",
        "Review frontend/OrderList.tsx\nFiles: frontend/OrderList.tsx",
        &mut Recorder::default(),
        &Interrupt::default(),
    );
    assert_eq!(result.status, Status::Done, "{result:?}");
    let requests = seen.lock().unwrap();
    let text = serde_json::to_string(&requests[0].messages).unwrap();
    assert!(text.contains("return price * quantity"), "Backend implementation was not supplied");
    assert!(text.contains("Review source backend/orderdesk/api/routes.py"));
}

#[test]
fn a_message_typed_before_the_person_stops_the_run_is_not_sent_on_its_own() {
    // (They say again what they still want: a message left over from a stopped run answered by itself
    // would be answered twice.)
    let tmp = tempfile::tempdir().unwrap();
    let (mut session, _) = session(tmp.path(), "true", vec![Reply { content: "Looking.".into(), ..Reply::default() }]);
    let interrupt = Interrupt::default();
    let mut io = Typing { at: vec![(1, "answer in Russian")], stop: Some(interrupt.clone()), ..Typing::default() };
    let result = session.run("chat", "what is in here?", &mut io, &interrupt);
    assert_eq!(result.status, Status::Cancelled, "{result:?}");
    assert!(io.unheard.is_empty(), "{:?}", io.unheard);
    assert!(io.inner.events.iter().any(
        |e| matches!(e, Event::Note { text, .. } if text.contains("Not sent") && text.contains("answer in Russian"))
    ));
}
