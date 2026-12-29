use super::super::live::Target;
use super::events::track;
use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[test]
fn retry_is_editable_and_does_not_submit_until_enter() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.here().last_task = "/review backend".into();
    a.here().failed = true;
    assert_eq!(a.context(), ["/retry · edit main · /review backend"]);
    a.editor.insert("/retry");
    a.on_enter().unwrap();
    assert_eq!(a.editor.text(), "/review backend");
    assert!(a.context().is_empty());
    assert!(a.here().busy.is_none());
}

#[test]
fn parallel_clarification_only_goes_to_the_named_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    for agent in [3, 8] {
        a.on_core(a.main, &Event::FlowStep { run: "audit".into(), flow: "check".into(), state: "test".into(), agent })
            .unwrap();
    }
    a.here().busy = Some(Busy::new());
    a.editor.set("also test the UI");
    a.on_enter().unwrap();
    assert_eq!(a.here().unread[0].text, "also test the UI");
    a.editor.set("#8 also test the UI");
    a.on_enter().unwrap();
    assert_eq!(a.ui[&8].unread[0].text, "also test the UI");
    a.on_core(a.main, &Event::AgentFinished { agent: 8 }).unwrap();
    a.editor.set("#8 late");
    a.on_enter().unwrap();
    assert_eq!(a.editor.text(), "#8 late");
    assert!(a.ui.get(&3).is_none_or(|ui| ui.unread.is_empty()));
}

#[test]
fn a_reply_to_a_background_question_does_not_answer_the_main_one() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.here().person = Some((5, "main".into()));
    a.ui.entry(3).or_default().person = Some((7, "other".into()));
    a.editor.set("#3 details");
    a.on_enter().unwrap();
    assert!(a.ui[&3].person.is_none());
    assert_eq!(a.here().person.as_ref().unwrap().0, 5);
}

#[test]
fn escape_closes_help_before_interrupting_work() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.here().busy = Some(Busy::new());
    a.on_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)).unwrap();
    assert!(a.help);
    a.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert!(!a.help);
    assert!(a.at_work());
}

#[test]
fn down_opens_the_only_running_task_and_escape_returns_to_main() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.agents.track(a.main, &Event::AgentStarted { agent: 7, title: "task 7".into(), retryable: true });
    a.agents.track(7, &Event::TurnStarted { turn: "1".into() });
    assert_eq!(a.agent_summary(), "1 running · ↓ open");
    a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
    assert_eq!(a.view, 7);
    assert!(a.view().aside);
    assert!(a.context().is_empty());
    assert_eq!(a.view().agents, "Agent 7 · Esc back to main");
    a.here().busy = Some(Busy::new());
    assert_eq!(a.view().agents, "Agent 7 · Esc back to main · Ctrl+C stop");
    a.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert_eq!(a.view, a.main);
    assert!(a.ui[&7].busy.is_some());
}

#[test]
fn answer_opens_the_waiting_task_and_preserves_the_main_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    for agent in [7, 8] {
        a.agents.track(a.main, &Event::AgentStarted { agent, title: format!("task {agent}"), retryable: true });
    }
    assert_eq!(a.agent_summary(), "2 running · ↓ list");
    a.editor.set("draft");
    let question = Event::QuestionAsked { id: 17, title: "choice".into(), question: "Which file?".into() };
    a.agents.track(8, &question);
    a.on_core(8, &question).unwrap();
    assert_eq!(a.agent_summary(), "1 needs you · Alt+↓ answer");
    a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
    assert_eq!(a.view, 8);
    assert!(a.view().read_only.is_none());
    assert_eq!(a.view().person, Some("Which file?"));
    a.switch(a.main).unwrap();
    assert_eq!(a.editor.text(), "draft");
    a.editor.set("");
    a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)).unwrap();
    assert_eq!(a.view, 8);
}

#[test]
fn chat_during_a_flow_keeps_the_step_available_for_clarifications() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    let main_event = |a: &mut App, event: Event| {
        a.agents.track(a.main, &event);
        a.on_core(a.main, &event).unwrap();
    };
    main_event(&mut a, Event::TurnStarted { turn: "flow".into() });
    a.on_core(a.main, &Event::FlowStep { run: "test".into(), flow: "audit".into(), state: "check".into(), agent: 4 })
        .unwrap();
    a.editor.insert("hi");
    a.on_enter().unwrap();
    assert_eq!(a.here().unread[0].text, "hi");
    assert!(a.ui.get(&4).is_none_or(|ui| ui.unread.is_empty()));
    main_event(&mut a, Event::TurnStarted { turn: "1".into() });
    main_event(&mut a, Event::TurnFinished { result: result() });
    assert_eq!(a.agents.info(a.main).unwrap().status, AgentStatus::Running);
    assert!(a.here().busy.is_some());
    a.editor.insert("#4 check tests");
    a.on_enter().unwrap();
    assert_eq!(a.ui[&4].unread[0].text, "check tests");
    main_event(&mut a, Event::TurnFinished { result: result() });
    assert_eq!(a.agents.info(a.main).unwrap().status, AgentStatus::Idle);
    assert!(a.here().busy.is_none());
    assert!(a.step.is_none());
}

#[test]
fn a_flow_question_and_follow_up_reach_the_running_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.on_core(a.main, &Event::FlowStep { run: "test".into(), flow: "audit".into(), state: "check".into(), agent: 9 })
        .unwrap();
    a.on_core(9, &Event::QuestionAsked { id: 17, title: "choice".into(), question: "Which file?".into() }).unwrap();
    a.editor.insert("main.rs");
    a.on_enter().unwrap();
    assert!(a.ui[&9].person.is_none());
    a.editor.insert("#9 also check input.rs");
    a.on_enter().unwrap();
    assert_eq!(a.ui[&9].unread[0].text, "also check input.rs");
    assert!(a.here().unread.is_empty());
}

#[test]
fn dictated_flow_replies_reach_the_step_and_ambiguous_replies_stay_in_the_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.step = Some("audit".into());
    a.step_agents = vec![9];
    a.ui.entry(9).or_default().person = Some((17, "Which file?".into()));
    a.voice_prompt("", "main.rs").unwrap();
    assert!(a.ui[&9].person.is_none());
    a.voice_prompt("", "check tests too").unwrap();
    assert_eq!(a.ui[&9].unread[0].text, "check tests too");
    a.step_agents.push(10);
    a.voice_prompt("", "follow up").unwrap();
    assert_eq!(a.editor.text(), "follow up");
    assert!(a.here().unread.is_empty());
}

#[test]
fn equal_messages_are_acknowledged_by_receipt() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.here().unread = (1..=2).map(|id| Queued { message: Some(id), ..typed("same", "same") }).collect();
    a.on_core(a.main, &Event::Heard { message: Some(2), text: "same".into() }).unwrap();
    assert_eq!(a.here().unread[0].message, Some(1));
    for _ in 0..2 {
        a.on_core(a.main, &Event::Unsent { message: Some(1), text: "same".into() }).unwrap();
    }
    assert_eq!(a.editor.text(), "same");
}

#[test]
fn flow_belongs_to_its_session_and_resumes_after_explicit_selection() {
    fn settle(a: &mut App) {
        wait_for(a, None);
    }

    fn wait_for(a: &mut App, note: Option<&str>) {
        let start = Instant::now();
        let mut switched = note.is_none();
        loop {
            for (id, e) in a.agents.poll() {
                if id == a.main
                    && let Event::Note { text, .. } = &e
                    && note.is_some_and(|note| text.starts_with(note))
                {
                    switched = true;
                }
                a.on_core(id, &e).unwrap();
            }
            if switched && a.ui.get(&a.main).is_none_or(|ui| ui.busy.is_none()) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".kleene/flows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("audit.toml"),
        r#"
start="clarify"
[states.clarify]
on={continue="confirm"}
[states.confirm]
on={approve="done",cancel="done"}
"#,
    )
    .unwrap();
    let mut a = app(tmp.path());
    a.editor.insert("/flow audit backend");
    a.on_enter().unwrap();
    settle(&mut a);
    assert_eq!(a.waits[0].state, "clarify");
    let session = a.kept.clone().unwrap();
    let run = a.waits[0].run.clone();
    let runs_dir = kleene_core::sessions::flow_runs(&tmp.path().join("sessions"), &session);
    a.agents.shutdown();
    drop(a);
    let mut b = app(tmp.path());
    settle(&mut b);
    assert!(b.waits.is_empty());
    assert!(b.flow_focus.is_none());
    b.editor.insert(&format!("/flow resume {run} continue"));
    b.on_enter().unwrap();
    settle(&mut b);
    assert!(b.waits.is_empty());
    assert_eq!(kleene_core::flows::waiting(&runs_dir)[0].at, "clarify");

    b.send_main(Command::Resume { id: Some(session.clone()) });
    wait_for(&mut b, Some("The conversation goes on."));
    assert_eq!(b.kept.as_ref(), Some(&session));
    assert_eq!(b.waits.len(), 1);
    assert_eq!(b.waits[0].state, "clarify");
    assert!(b.flow_focus.is_none());
    b.send_main(Command::Clear);
    wait_for(&mut b, Some("A new conversation."));
    assert!(b.kept.is_none());
    assert!(b.waits.is_empty());
    b.send_main(Command::Resume { id: Some(session.clone()) });
    wait_for(&mut b, Some("The conversation goes on."));
    assert_eq!(b.kept.as_ref(), Some(&session));
    b.editor.insert("ordinary chat message");
    b.on_enter().unwrap();
    assert!(b.editor.is_empty());
    assert!(b.here().busy.is_some());
    b.agents.shutdown();
    drop(b);
    let mut b = app(tmp.path());
    b.send_main(Command::Resume { id: Some(session.clone()) });
    wait_for(&mut b, Some("The conversation goes on."));
    assert_eq!(b.kept.as_ref(), Some(&session));
    b.editor.insert("/flow");
    b.on_enter().unwrap();
    settle(&mut b);
    assert_eq!(b.flow_focus, Some(0));
    b.editor.insert("1 файл и токены тоже");
    b.on_enter().unwrap();
    settle(&mut b);
    let saved = kleene_core::flows::waiting(&runs_dir);
    assert_eq!(saved[0].reports["clarify"], "1 файл и токены тоже");
    assert_eq!(b.waits[0].state, "confirm");
    b.editor.insert("what?");
    b.on_enter().unwrap();
    assert_eq!(b.editor.text(), "what?");
    b.editor.set("1");
    b.on_enter().unwrap();
    settle(&mut b);
    assert!(b.waits.is_empty());
    assert!(kleene_core::flows::waiting(&runs_dir).is_empty());
}

#[test]
fn paused_flows_switch_with_tab_and_escape_returns_to_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    for run in ["a", "b"] {
        a.on_core(
            a.main,
            &Event::FlowWaits {
                run: run.into(),
                revision: 0,
                input: run.into(),
                flow: "audit".into(),
                state: "check".into(),
                words: vec!["approve".into()],
            },
        )
        .unwrap();
    }
    assert_eq!(a.flow_focus, Some(1));
    a.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
    assert_eq!(a.flow_focus, Some(0));
    assert!(a.waits[0].reply("maybe").is_none());
    assert_eq!(a.waits[0].reply("approve with tests").unwrap(), "resume a@0 approve with tests");
    a.on_esc().unwrap();
    assert!(a.flow_focus.is_none());
    assert_eq!(a.waits.len(), 2);
}

#[test]
fn rejection_restores_only_the_rejected_message() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.view = 7;
    a.here().unread = vec![typed("A", "A"), typed("B", "B")];
    a.on_core(7, &Event::Unsent { message: None, text: "B".into() }).unwrap();
    assert_eq!(a.editor.text(), "B");
}

#[test]
fn cancellation_restores_unread_input() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.view = 7;
    a.here().unread.push(typed("A", "A"));
    let mut r = result();
    r.stop = Some(kleene_core::events::Stop::Cancelled);
    a.on_core(7, &Event::TurnFinished { result: r }).unwrap();
    assert_eq!(a.editor.text(), "A");
    assert!(a.here().unread.is_empty());
}

#[test]
fn rejection_after_switch_preserves_both_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    a.editor.insert("main draft");
    a.ui.entry(7).or_default().unread.push(typed("private", "private"));
    a.on_core(7, &Event::Unsent { message: None, text: "private".into() }).unwrap();
    assert_eq!(a.editor.text(), "main draft");
    a.switch(7).unwrap();
    assert_eq!(a.editor.text(), "private");
    a.on_esc().unwrap();
    assert_eq!(a.editor.text(), "main draft");
}
#[test]
fn with_no_server_the_agents_on_this_computer_are_offered_by_their_commands() {
    assert_eq!(
        super::agents_hint(&["claude", "codex"]).unwrap(),
        " Or work without a server, with an agent on this computer: /model claude or /model codex."
    );
    assert!(super::agents_hint(&["codex"]).unwrap().ends_with(": /model codex."));
    assert!(super::agents_hint(&["cursor-agent"]).unwrap().ends_with(": /model cursor."));
    assert!(super::agents_hint(&[]).is_none());
}

fn app(root: &std::path::Path) -> App {
    let setup = kleene_core::chat::Setup {
        root: root.into(),
        model: "test".into(),
        base_url: "http://127.0.0.1:9/v1".into(),
        api_key: None,
        effort: Effort::Medium,
        mode: Mode::Manual,
        budget: kleene_core::budget::Budget::default(),
        settings_files: Vec::new(),
        instructions: Vec::new(),
        sessions_dir: Some(root.join("sessions")),
        sandbox: None,
        search: None,
        servers: Vec::new(),
        memory: None,
        alone: false,
        skill_dirs: Vec::new(),
        agent_dirs: Vec::new(),
        flow_dirs: vec![root.join(".kleene/flows")],
        fallback: Vec::new(),
        max_turns: None,
        max_budget_usd: None,
    };
    App::new(setup, Live::inline())
}

fn typed(text: &str, display: &str) -> Queued {
    Queued { message: None, text: text.into(), display: display.into(), dictated: false }
}

fn result() -> kleene_core::events::TurnResult {
    kleene_core::events::TurnResult {
        turn: "1".into(),
        status: kleene_core::events::Status::Done,
        stop: None,
        reason: None,
        answer: String::new(),
        files_changed: Vec::new(),
        stats: kleene_core::events::Stats::default(),
    }
}

#[test]
fn failed_background_task_protects_drafts_and_retries_the_original_request() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    let task = "check\nthe parser";
    let id = 7;
    app.agents.track(app.main, &Event::AgentStarted { agent: id, title: task.into(), retryable: true });
    let mut failed = result();
    failed.status = kleene_core::events::Status::Failed;
    let finished = Event::TurnFinished { result: failed };
    app.agents.track(id, &finished);
    app.notify(id, &finished).unwrap();
    assert!(app.flash.is_none());
    assert_eq!(app.agents.info(id).unwrap().status, AgentStatus::Failed);
    assert_eq!(app.view().agents, "1 failed · ↓ review");
    assert!(app.view().tray.is_empty());
    assert!(frame::frame(&app.view()).targets.iter().any(|(_, target)| *target == Target::Agents));
    app.click_target(Target::Agents).unwrap();
    assert_eq!(app.view().tray.len(), 2);
    assert!(app.view().agents.is_empty());
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    app.editor.set("/re");
    app.popup = Some(0);
    assert!(app.popup_open());
    app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
    assert!(!app.popup_open());
    assert_eq!(app.view().tray.len(), 2);
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert!(app.popup_open());
    assert_eq!(app.editor.text(), "/re");
    app.editor.set("main draft");
    app.switch(id).unwrap();
    assert_eq!(app.task_title(id, 5), "check the parser");
    assert_eq!(app.view().read_only.as_deref(), Some("Failed · R retry · E edit · Esc back"));
    assert!(app.view().tray.is_empty());
    assert!(app.view().agents.is_empty());
    app.editor.insert("task draft");
    app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)).unwrap();
    app.on_paste("ignored");
    assert!(app.words_in_input("", "ignored".into()).is_none());
    assert_eq!(app.editor.text(), "task draft");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, id);
    app.on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE)).unwrap();
    assert_eq!(app.editor.text(), task);
    assert!(app.view().read_only.is_none());
    app.on_paste(" now");
    assert_eq!(app.editor.text(), "check\nthe parser now");
    assert!(app.words_in_input("", "ignored".into()).is_none());
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.editor.text(), "task draft");
    app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, app.main);
    assert_eq!(app.editor.text(), "main draft");
    assert_eq!(app.ui[&id].draft.text(), "task draft");
    let second = wait_for_retry(&mut app, id);
    assert_eq!(app.agents.info(second).unwrap().name, task);
    app.agents.track(second, &Event::TurnFinished { result: result() });
    app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)).unwrap();
    assert_eq!(app.view().tray.len(), 2);
    assert!(app.view().tray[1].text().contains("2 attempts · check the parser"));
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, second);
    assert!(app.context()[0].contains("← previous"));
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, id);
    assert_eq!(app.editor.text(), "task draft");
    assert!(!app.agents.info(id).unwrap().can_retry());
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, second);
    app.on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE)).unwrap();
    app.on_paste(" now");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.view, app.main);
    assert_eq!(app.editor.text(), "main draft");
    let third = wait_for_retry(&mut app, second);
    assert_eq!(app.agents.info(third).unwrap().name, "check\nthe parser now");
    assert_eq!(app.agents.info(third).unwrap().attempt, 3);
    app.agents.track(app.main, &Event::AgentStarted { agent: 8, title: task.into(), retryable: true });
    assert_eq!(tray::choices(app.agents.list(), app.main).len(), 3);
}

fn wait_for_retry(app: &mut App, id: AgentId) -> AgentId {
    let start = Instant::now();
    loop {
        app.agents.poll();
        if let Some(next) = app.agents.info(id).unwrap().next {
            assert!(app.agents.info(next).unwrap().retryable);
            return next;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn escape_dismisses_completion_without_erasing_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.editor.insert("/he");
    assert!(app.popup_open());
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.editor.text(), "/he");
    assert!(!app.popup_open());
    app.on_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)).unwrap();
    assert!(app.popup_open());
}

#[test]
fn tab_completes_a_flow_name_after_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.flows = vec![("review-loop".into(), "review until it passes".into()), ("release".into(), "ship".into())];
    app.editor.insert("/flow rev");
    app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)).unwrap();
    assert_eq!(app.editor.text(), "/flow review-loop ");
}

#[test]
fn a_message_only_completed_does_not_send_the_one_that_waits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    let main = app.main;
    app.here().queued.push(typed("first", "first"));
    app.ui.entry(main).or_default().busy = Some(Busy::new());
    app.editor.insert("/he");
    assert!(app.popup_open());
    app.send_now().unwrap();
    assert!(app.editor.text().starts_with("/help"), "{}", app.editor.text());
    assert_eq!(app.here().queued.len(), 1);
}

#[test]
fn footer_follows_the_visible_agents_actual_effort_and_restores_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    let other = 1;
    track(app.ui.entry(app.main).or_default(), &Event::ModelStarted { effort: Effort::Max, model: None });
    track(app.ui.entry(other).or_default(), &Event::ModelStarted { effort: Effort::Low, model: None });
    assert_eq!(app.view().effort, Effort::Max);
    app.view = other;
    assert_eq!(app.view().effort, Effort::Low);
    app.view = app.main;
    track(app.here(), &Event::ModelStarted { effort: Effort::None, model: None });
    assert_eq!(app.view().effort, Effort::None);
    let opus = Some("claude:opus".to_string());
    track(app.here(), &Event::ModelStarted { effort: Effort::Low, model: opus });
    assert_eq!(app.view().chosen, Some("claude:opus"));
    track(app.here(), &Event::TurnFinished { result: result() });
    assert_eq!(app.view().chosen, None);
    assert_eq!(app.view().effort, Effort::Medium);
    assert_eq!(app.ui[&other].effort, Some(Effort::Low));
}

#[test]
fn control_keys_do_not_insert_letters_and_exit_works_from_the_tray() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL)).unwrap();
    assert!(app.editor.is_empty());
    app.tray_focus = Some(0);
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
    assert!(app.tray_focus.is_none());
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
    assert!(app.quit);
}

#[test]
fn the_first_reasoning_of_a_turn_is_shown_in_full_and_the_rest_as_the_person_chose() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    assert!(app.reasoning, "all reasoning is in full unless the person collapsed it");
    app.reasoning = false;
    let id = app.main;
    let thought = Event::Thought { text: "I take it on".into(), seconds: 2.0 };
    let turn = Event::TurnStarted { turn: "go".into() };
    track(app.ui.entry(id).or_default(), &turn);
    assert!(app.options_for(id, &thought).reasoning, "the first is in full");
    assert!(!app.options_for(id, &thought).reasoning, "the next is short");
    assert!(!app.options_for(id, &turn).reasoning);
    track(app.ui.entry(id).or_default(), &turn);
    assert!(app.options_for(id, &thought).reasoning, "a new turn has a first again");
}

#[test]
fn ctrl_o_opens_the_log_of_a_running_command_and_the_next_command_starts_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    track(app.here(), &Event::ToolStarted { title: "Shell(make)".into(), waits: false });
    track(app.here(), &Event::ToolProgress { lines: vec!["step 1".into()] });
    let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
    app.on_key(ctrl_o).unwrap();
    assert!(app.here().busy.as_ref().unwrap().log_open);
    app.on_key(ctrl_o).unwrap();
    assert!(!app.here().busy.as_ref().unwrap().log_open);
    assert!(app.reasoning, "the log took the key");
    app.click_target(Target::Log).unwrap();
    track(app.here(), &Event::ToolStarted { title: "Shell(make test)".into(), waits: false });
    let busy = app.here().busy.as_ref().unwrap();
    assert!(busy.log.is_empty() && !busy.log_open);
}

#[test]
fn a_command_waits_for_the_current_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    app.editor.insert("/review the parser");
    app.on_enter().unwrap();
    assert_eq!(app.here().queued, [typed("/review the parser", "/review the parser")]);
}

#[test]
fn pasted_text_is_queued_in_full_and_is_not_treated_as_completion() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    app.editor.insert("/review this: ");
    app.editor.paste("one\ntwo\nthree\nfour");
    app.on_enter().unwrap();
    let queued = &app.here().queued[0];
    assert_eq!(queued.text, "/review this: one\ntwo\nthree\nfour");
    assert_eq!(queued.display, "/review this: [Pasted text · 4 lines]");
    // A plain message is not queued: it goes to the run at work, as in Claude Code.
    app.editor.insert("and post a comment");
    app.on_enter().unwrap();
    assert_eq!(app.here().queued.len(), 1);
}

#[test]
fn a_message_typed_while_it_works_waits_in_sight_until_the_model_reads_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    app.editor.insert("and the tests");
    app.on_enter().unwrap();
    assert_eq!(app.view().unread, ["and the tests"]);
    app.on_core(app.main, &Event::Heard { message: None, text: "something else".into() }).unwrap();
    assert_eq!(app.view().unread, ["and the tests"]);
    app.on_core(app.main, &Event::Heard { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
    assert!(app.view().unread.is_empty());
    // (Stopped before it was read: it is the person's again, as they typed it.)
    app.voice_prompt("", "and the docs").unwrap();
    let sent = app.here().unread[0].text.clone();
    assert_ne!(sent, "and the docs", "the voice's note goes with it");
    app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: sent }).unwrap();
    assert!(app.view().unread.is_empty());
    assert_eq!(app.editor.text(), "and the docs");
    assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
}

#[test]
fn a_message_taken_back_with_up_is_not_said_to_have_stopped_the_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    app.editor.insert("and the tests");
    app.on_enter().unwrap();
    app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)).unwrap();
    app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
    assert_eq!(app.editor.text(), "and the tests");
    assert!(app.here().busy.is_some(), "the turn works on");
    assert!(app.flash.as_ref().is_some_and(|(f, _)| !f.starts_with("Stopped")), "{:?}", app.flash);
    // (The next one comes back because the turn was stopped: said so.)
    app.on_enter().unwrap();
    app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
    assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
    // (Read before ↑ reached it: the ↑ is forgotten, and a stop after it is a stop.)
    app.on_enter().unwrap();
    app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)).unwrap();
    app.on_core(app.main, &Event::Heard { message: Some(app.receipt), text: "and the tests".into() }).unwrap();
    app.editor.insert("one more");
    app.on_enter().unwrap();
    app.on_core(app.main, &Event::Unsent { message: Some(app.receipt), text: "one more".into() }).unwrap();
    assert!(app.flash.as_ref().is_some_and(|(f, _)| f.starts_with("Stopped.")));
}

#[test]
fn a_message_typed_at_a_background_agent_is_that_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.view = 3;
    app.here().busy = Some(Busy::new());
    app.editor.insert("look at the parser too");
    app.on_enter().unwrap();
    assert_eq!(app.ui[&3].unread.len(), 1);
    assert!(app.ui.get(&app.main).is_none_or(|u| u.unread.is_empty()));
}

#[test]
fn a_dictated_message_while_it_works_goes_to_the_run_at_work_and_its_end_is_said() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.here().busy = Some(Busy::new());
    app.voice_prompt("", "and fix the tests too").unwrap();
    assert!(app.here().queued.is_empty(), "not kept for after the run: the run reads it at its next step");
    assert!(app.here().busy.is_some(), "the same run goes on");
    assert!(app.voice_turn && app.voice_agent == Some(app.main), "the person speaks to it now");
}

#[test]
fn a_dictated_request_with_nothing_at_work_is_the_voice_s_run_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.voice_prompt("", "what is left to do").unwrap();
    assert!(app.voice_turn && app.voice_agent == Some(app.main));
    assert!(app.here().busy.is_some() && app.here().queued.is_empty());
}

#[test]
fn ctrl_f_toggles_voice_and_can_dismiss_the_download_without_touching_input() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = app(tmp.path());
    let mut setup = crate::settings::voice(&[]);
    setup.dir = tmp.path().to_owned();
    a.set_voice(setup, "test");
    a.editor.insert("draft");
    let key = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL);
    a.on_key(key).unwrap();
    assert_eq!(a.voice_ask.as_ref().unwrap().what.len(), 2);
    a.on_key(key).unwrap();
    assert!(a.voice_ask.is_none() && a.voice.is_none());
    a.voice = Some(voice::Voice::mute());
    a.on_key(key).unwrap();
    assert!(a.voice.is_none());
    assert_eq!(a.editor.text(), "draft");
}

#[test]
fn a_request_dictated_while_the_download_is_asked_about_keeps_its_voice() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app(tmp.path());
    app.voice = Some(voice::Voice::mute());
    app.voice_ask = Some(picker::Download::new(vec![("speech", 1)], String::new()));
    app.voice_turn = true;
    app.on_key(KeyEvent::from(KeyCode::Char('y'))).unwrap();
    assert!(app.voice_ask.is_none(), "the card was answered");
    assert!(app.voice.is_some() && app.voice_turn, "the voice that was asked still answers");
}

#[test]
fn the_editor_s_command_is_read_in_words_and_quotes_keep_a_path_with_spaces_whole() {
    assert_eq!(command_words("code -w"), ["code", "-w"]);
    assert_eq!(
        command_words(r#""C:\Program Files\N++\n.exe"  -multiInst"#),
        [r"C:\Program Files\N++\n.exe", "-multiInst"]
    );
    assert_eq!(command_words("'my editor' ''"), ["my editor", ""]);
    assert!(command_words("  ").is_empty());
}
