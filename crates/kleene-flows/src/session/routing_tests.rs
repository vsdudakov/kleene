use super::*;
use crate::model::{Delta, ModelError, ToolCall};
use std::collections::VecDeque;
use std::sync::Mutex;

fn flows() -> Vec<crate::flow::Entry> {
    choosable(&crate::flow::Library::new(Vec::new()))
}

struct Scripted {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<(Vec<serde_json::Value>, serde_json::Value)>>,
}

impl Model for Scripted {
    fn name(&self) -> &'static str {
        "classifier-test"
    }
    fn complete(&self, request: &Request<'_>, _: &Interrupt, _: &mut dyn FnMut(&Delta)) -> Result<Reply, ModelError> {
        assert!(request.require_tool);
        assert_eq!(request.max_tokens, 256);
        self.requests.lock().unwrap().push((request.messages.to_vec(), request.tools.clone()));
        Ok(self.replies.lock().unwrap().pop_front().expect("classification is bounded"))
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
        Answer::No { say: None }
    }
    fn mode(&mut self) -> Mode {
        Mode::Ask
    }
}

fn selection(flow: &str, project: &str) -> Reply {
    Reply {
        tool_calls: vec![ToolCall {
            id: "choice".into(),
            name: "choose_flow".into(),
            arguments: json!({"flow": flow, "project": project}).to_string(),
        }],
        usage: Some(crate::model::Usage { estimated: false, prompt: 100, completion: 10, cached: None }),
        ..Reply::default()
    }
}

#[test]
fn original_requests_in_different_languages_go_to_the_model_with_a_closed_flow_list() {
    let root = Path::new("/project");
    let projects = BTreeMap::from([("current".into(), root.to_path_buf())]);
    for request in [
        "please review underdy changes",
        "проверь изменения в underdy",
        "revisa los cambios",
        "检查代码变更",
        "ստուգիր փոփոխությունները",
    ] {
        let model = Scripted {
            replies: Mutex::new(VecDeque::from([selection("review", "current")])),
            requests: Mutex::default(),
        };
        let mut stats = Stats::default();
        let selected = choose(
            &flows(),
            &model,
            request,
            root,
            &projects,
            &[],
            "",
            &mut Recorder::default(),
            &Interrupt::default(),
            &mut stats,
        )
        .unwrap();
        assert_eq!(selected.flow, "review");
        assert_eq!(stats.model_calls, 1);
        assert_eq!((stats.tokens_sent, stats.tokens_received), (100, 10));
        let requests = model.requests.lock().unwrap();
        let (messages, tools) = &requests[0];
        let payload: serde_json::Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(payload["request"], request);
        assert_eq!(
            tools[0]["function"]["parameters"]["properties"]["flow"]["enum"],
            json!(flows().iter().map(|f| f.name.clone()).collect::<Vec<_>>())
        );
        assert_eq!(tools.as_array().unwrap().len(), 1, "no execution tools are offered to classification");
    }
}

#[test]
fn an_invalid_choice_is_repaired_once_and_never_executed() {
    let root = Path::new("/project");
    let projects = BTreeMap::from([("current".into(), root.to_path_buf())]);
    let model = Scripted {
        replies: Mutex::new(VecDeque::from([selection("task-commit", "current"), selection("spike", "current")])),
        requests: Mutex::default(),
    };
    let mut stats = Stats::default();
    assert_eq!(
        choose(
            &flows(),
            &model,
            "explain this",
            root,
            &projects,
            &[],
            "",
            &mut Recorder::default(),
            &Interrupt::default(),
            &mut stats
        )
        .unwrap()
        .flow,
        "spike"
    );
    assert_eq!(stats.model_calls, 2);
    assert_eq!(stats.tokens_sent, 200);
    assert_eq!(model.requests.lock().unwrap()[1].0.len(), 3);
    // (A project it made up, a path or a word misheard, is never where the work goes: the current one is.)
    for made_up in ["/arbitrary/path", "Codeclaw"] {
        let choice = parse_choice(&flows(), &selection("review", made_up), &projects).unwrap();
        assert_eq!((choice.flow.as_str(), choice.project.as_str()), ("review", "current"));
    }
}

#[test]
fn repeated_invalid_choices_stop_and_free_text_cannot_invoke_a_tool() {
    let root = Path::new("/project");
    let projects = BTreeMap::from([("current".into(), root.to_path_buf())]);
    let model = Scripted {
        replies: Mutex::new(VecDeque::from([
            Reply { content: "shell rm -rf project".into(), ..Reply::default() },
            selection("unknown", "current"),
        ])),
        requests: Mutex::default(),
    };
    let mut stats = Stats::default();
    let error = choose(
        &flows(),
        &model,
        "hello",
        root,
        &projects,
        &[],
        "",
        &mut Recorder::default(),
        &Interrupt::default(),
        &mut stats,
    )
    .unwrap_err();
    assert!(error.contains("classifier failed"));
    assert_eq!(stats.model_calls, 2);
}

#[test]
fn a_cancelled_classifier_makes_no_model_call() {
    let model = Scripted { replies: Mutex::default(), requests: Mutex::default() };
    let interrupt = Interrupt::default();
    interrupt.raise();
    let mut stats = Stats::default();
    assert!(
        choose(
            &flows(),
            &model,
            "hello",
            Path::new("/p"),
            &BTreeMap::new(),
            &[],
            "",
            &mut Recorder::default(),
            &interrupt,
            &mut stats
        )
        .is_err()
    );
    assert_eq!(stats.model_calls, 0);
}

#[test]
fn unrelated_neighboring_projects_are_not_classifier_choices() {
    let root = Path::new("/project");
    let projects =
        BTreeMap::from([("current".into(), root.to_path_buf()), ("neighbor".into(), PathBuf::from("/neighbor"))]);
    let model = Scripted {
        replies: Mutex::new(VecDeque::from([selection("fix", "neighbor"), selection("fix", "current")])),
        requests: Mutex::default(),
    };
    let result = choose(
        &flows(),
        &model,
        "Исправь расчёт скидки",
        root,
        &projects,
        &[],
        "",
        &mut Recorder::default(),
        &Interrupt::default(),
        &mut Stats::default(),
    )
    .unwrap();
    assert_eq!(result.project, "current");
    assert_eq!(
        model.requests.lock().unwrap()[0].1[0]["function"]["parameters"]["properties"]["project"]["enum"],
        json!(["current"])
    );
    assert!(mentioned_project("проверь ~/Projects/neighbor", "neighbor"));
    assert!(!mentioned_project("neighboring code", "neighbor"));
}

#[test]
fn whether_the_result_is_to_be_posted_is_the_choosers_answer_and_false_when_it_gives_none() {
    let projects = BTreeMap::from([("current".to_string(), PathBuf::from("/project"))]);
    let chosen = |arguments: serde_json::Value| {
        let reply = Reply {
            tool_calls: vec![ToolCall {
                id: "choice".into(),
                name: "choose_flow".into(),
                arguments: arguments.to_string(),
            }],
            ..Reply::default()
        };
        parse_choice(&flows(), &reply, &projects).unwrap()
    };
    assert!(!chosen(json!({"flow": "review", "project": "current"})).publish);
    let posted = chosen(json!({"flow": "review", "project": "current", "intent": "read", "publish": true}));
    assert!(posted.publish, "posting the report leaves the review's intent a read");
    // (An agent's own wording of the answer is read, not thrown away: Codex calls the flow `workflow`,
    // leaves out the project, adds a field, or gives an intent the workflow it chose does not have.)
    let worded = chosen(json!({"workflow": "review", "reason": "a pull request", "intent": "change"}));
    assert_eq!((worded.flow.as_str(), worded.project.as_str()), ("review", "current"));
    assert_eq!(worded.intent, Some(crate::config::TaskIntent::Read));
    assert!(system(&flows()).contains("`publish` is true only when the request also asks"));
}
