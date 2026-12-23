use super::*;
use crate::tools::Effect;

fn channel() -> (Arc<Channel>, Receiver<Event>) {
    let (sink, events) = mpsc::channel();
    let channel = Channel {
        events: sink,
        waiting: Mutex::new(BTreeMap::new()),
        next_id: AtomicU64::new(0),
        mode: Mutex::new(Mode::Manual),
        said: Mutex::new(Vec::new()),
        switching: Mutex::default(),
        pending: Arc::default(),
        sent_now: AtomicBool::new(false),
        shut: AtomicBool::new(false),
        kinds: Vec::new(),
        busy: AtomicBool::new(false),
        background: Mutex::default(),
        stopper: Mutex::default(),
    };
    (Arc::new(channel), events)
}

fn ask(channel: &Arc<Channel>, agent: u32) -> std::thread::JoinHandle<Answer> {
    let channel = Arc::clone(channel);
    let question = Question {
        title: "Shell(ls)".into(),
        question: "Run it?".into(),
        effect: Effect::Execute,
        preview: None,
        publication: false,
        agent,
        open: false,
        plan: None,
        kind: None,
    };
    std::thread::spawn(move || channel.ask(question))
}

#[test]
fn a_stopped_agents_question_is_answered_and_the_others_wait_on() {
    let (channel, events) = channel();
    let (main, background) = (ask(&channel, 0), ask(&channel, 2));
    // (In either order: the main agent's as it is, agent 2's under its number.)
    let (mut mains, mut agent_2) = (0, 0);
    for _ in 0..2 {
        match events.recv().unwrap() {
            Event::PermissionAsked { .. } => mains += 1,
            Event::Agent { agent: 2, event } if matches!(*event, Event::PermissionAsked { .. }) => agent_2 += 1,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((mains, agent_2), (1, 1));
    channel.answer_agent(2, &Answer::No { say: None });
    assert_eq!(background.join().unwrap(), Answer::No { say: None });
    assert!(!main.is_finished(), "the main agent's question still waits");
    let id = *channel.waiting.lock().unwrap().keys().next().unwrap();
    channel.answered(id, Answer::Yes);
    assert_eq!(main.join().unwrap(), Answer::Yes);
}

#[test]
fn a_message_typed_during_a_turn_is_heard_only_once_it_is_read() {
    let (channel, events) = channel();
    channel.said.lock().unwrap().push("and the tests".into());
    assert!(events.try_recv().is_err(), "it waits, and the person sees that it does");
    assert_eq!(channel.said(), ["and the tests"]);
    assert_eq!(events.try_recv().unwrap(), Event::Heard { message: None, text: "and the tests".into() });
    assert!(channel.said().is_empty() && events.try_recv().is_err());
}

#[test]
fn sent_now_twice_while_a_call_waits_sends_it_to_the_background_and_stops_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (channel, _events) = channel();
    let chat = Chat::new(crate::chat::setup_for_tests(tmp.path(), "http://127.0.0.1:9/v1"), channel.clone());
    let (background, interrupt) = (chat.background(), chat.interrupt());
    channel.said.lock().unwrap().push("and this".into());
    let waiting = background.wait();
    channel.send_now(&background, &interrupt);
    assert!(waiting.sent() && !interrupt.is_raised());
    // (The call returned, its message not read yet: pressed again, the turn goes on all the same.)
    drop(waiting);
    channel.send_now(&background, &interrupt);
    assert!(!interrupt.is_raised(), "a second press stopped the turn");
    assert!(background.message_first());
    // (Read, and another message sent now with no call waiting: that one stops the turn.)
    assert_eq!(channel.said(), ["and this"]);
    channel.said.lock().unwrap().push("and that".into());
    channel.send_now(&background, &interrupt);
    assert!(interrupt.is_raised());
}

/// Waits until the message is stopped: its turn cancelled, or, sent as the turn before was still ending, unsent.
fn stopped(session: &Handle) {
    loop {
        match session.events.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
            Event::TurnFinished { result } => {
                return assert_eq!(result.stop, Some(crate::events::Stop::Cancelled));
            }
            Event::Unsent { .. } => return,
            _ => {}
        }
    }
}

#[test]
fn queued_clarifications_cross_a_successful_switch_only() {
    let (channel, events) = channel();
    let mut next = VecDeque::new();
    for ok in [false, true] {
        *channel.switching.lock().unwrap() = Some(vec![Pending { message: Some(41), text: "new conversation".into() }]);
        channel.switched(ok, &mut next);
        if ok {
            assert_eq!(next.pop_front().unwrap(), "new conversation");
            assert!(matches!(events.try_recv().unwrap(), Event::Heard { message: Some(41), .. }));
        } else {
            assert!(next.is_empty());
            assert!(matches!(events.try_recv().unwrap(), Event::Unsent { message: Some(41), .. }));
        }
    }
}

#[test]
fn interactive_input_preempts_a_silent_model_in_the_same_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session =
        spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
    session.commands.send(Command::Say { text: "start".into() }).unwrap();
    let mut receipts = 0;
    let mut started: Option<std::time::Instant> = None;
    loop {
        let e = session.events.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        match e {
            Event::ModelStarted { .. } => {
                if let Some(at) = started {
                    eprintln!("follow-up latency {:?}", at.elapsed());
                    break;
                }
                started = Some(std::time::Instant::now());
                session.commands.send(Command::Submit { agent: 0, message: 42, text: "clarification".into() }).unwrap();
            }
            Event::Heard { message: Some(42), .. } => receipts += 1,
            Event::Unsent { .. } | Event::TurnFinished { .. } => panic!("unexpected {e:?}"),
            _ => {}
        }
    }
    assert_eq!(receipts, 1);
    session.commands.send(Command::Shutdown).unwrap();
}

#[test]
fn ready_reports_are_joined_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (channel, _events) = channel();
    let (chat, _listener) = silent_chat(tmp.path(), &channel);
    let a = ended_command(&chat);
    let b = ended_command(&chat);
    let joined = chat.agents().ready_reports(a).unwrap();
    assert!(joined.contains(&format!("Command {a}")) && joined.contains(&format!("Command {b}")));
    assert_eq!(chat.agents().ready_reports(b), None);
}

#[test]
fn a_waiting_message_sent_at_once_interrupts_the_reply_and_is_the_next_turn() {
    let tmp = tempfile::tempdir().unwrap();
    // (A server that takes the connection and never answers: a reply being written, which cannot move.)
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session =
        spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
    let send = |command| session.commands.send(command).unwrap();
    let until = |wanted: &dyn Fn(&Event) -> bool| {
        let mut seen = Vec::new();
        loop {
            let event = session.events.recv_timeout(std::time::Duration::from_secs(20)).expect("the event");
            let found = wanted(&event);
            seen.push(event);
            if found {
                return seen;
            }
        }
    };
    let asked = |e: &Event| matches!(e, Event::ModelStarted { .. });
    send(Command::Say { text: "work".into() });
    until(&asked);
    // (With nothing waiting it is nothing: the turn works on.)
    send(Command::SendNow);
    send(Command::Say { text: "and this".into() });
    send(Command::SendNow);
    let seen = until(&asked);
    let stops = seen.iter().filter_map(|e| match e {
        Event::TurnFinished { result } => Some(result.stop),
        _ => None,
    });
    assert_eq!(stops.collect::<Vec<_>>(), [Some(crate::events::Stop::Cancelled)]);
    assert!(seen.contains(&Event::Heard { message: None, text: "and this".into() }), "{seen:?}");
    assert!(!seen.iter().any(|e| matches!(e, Event::Unsent { .. })), "{seen:?}");
    // (The model is told it waited: its reply begins with a word to the person, not with the work alone. It is
    // told as it is asked, just after it started.)
    std::thread::sleep(std::time::Duration::from_secs(1));
    silent.set_nonblocking(true).unwrap();
    let mut asked = String::new();
    while let Ok((mut connection, _)) = silent.accept() {
        connection.set_nonblocking(false).unwrap();
        connection.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = std::io::Read::read(&mut connection, &mut buf) {
            asked.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    }
    let meanwhile = asked.matches("came while you worked on the turn before").count();
    assert_eq!(meanwhile, 1, "{asked}");
    send(Command::Shutdown);
}

/// A chat for `channel`, its model a server that takes the connection and never answers; and that server.
fn silent_chat(root: &std::path::Path, channel: &Arc<Channel>) -> (Chat, std::net::TcpListener) {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let setup = crate::chat::setup_for_tests(root, &format!("http://{}/v1", silent.local_addr().unwrap()));
    (Chat::new(setup, Arc::clone(channel) as Arc<dyn Frontend>), silent)
}

/// A command of the main agent's that ended, its report not taken: its number.
fn ended_command(chat: &Chat) -> u32 {
    let agents = chat.agents();
    let shown = Arc::new(crate::frontend::Tagged::new(0, agents.frontend()));
    let id = agents.adopt_command("make", crate::Interrupt::default(), shown, 0);
    assert!(agents.finish(id, crate::agents::broke("make".into(), &"it broke")).is_none());
    id
}

#[test]
fn a_report_that_comes_as_the_person_s_message_is_on_its_way_is_told_after_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (channel, _events) = channel();
    let (chat, silent) = silent_chat(tmp.path(), &channel);
    let id = ended_command(&chat);
    // (The command ended just as the person wrote: its report, then their message, on their way to the worker.)
    let (work, queue) = mpsc::channel();
    work.send(Command::AgentEnded { agent: id }).unwrap();
    channel.busy.store(true, Ordering::SeqCst);
    work.send(Command::Say { text: "hello there".into() }).unwrap();
    let worker = Arc::clone(&channel);
    std::thread::spawn(move || run(chat, &worker, &queue));
    // (The first turn never ends: what it was on is the one asked.)
    std::thread::sleep(std::time::Duration::from_secs(1));
    silent.set_nonblocking(true).unwrap();
    let mut asked = String::new();
    while let Ok((mut connection, _)) = silent.accept() {
        connection.set_nonblocking(false).unwrap();
        connection.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = std::io::Read::read(&mut connection, &mut buf) {
            asked.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    }
    assert!(asked.contains("hello there"), "{asked}");
    assert!(!asked.contains("ended while no turn of yours waited"), "{asked}");
}

#[test]
fn a_new_conversation_stops_the_background_work_of_the_one_before_and_takes_none_of_its_reports() {
    let tmp = tempfile::tempdir().unwrap();
    let (channel, _events) = channel();
    let (chat, _silent) = silent_chat(tmp.path(), &channel);
    let ended = ended_command(&chat);
    let stop = crate::Interrupt::default();
    let shown = Arc::new(crate::frontend::Tagged::new(0, chat.agents().frontend()));
    let working = chat.agents().adopt_command("serve", stop.clone(), shown, 0);
    let mut later = VecDeque::from([ended]);
    let said = leave_behind(&chat, &mut later);
    assert_eq!(said, format!(" The background work of the one before is stopped: {working}."));
    assert!(stop.is_raised() && later.is_empty());
    assert_eq!(chat.agents().unreported(ended), None, "its report is not told in the new conversation");
    // (Stopped, it ends, as its thread would end it.)
    chat.agents().finish(working, crate::agents::broke("serve".into(), &"stopped"));
    assert_eq!(leave_behind(&chat, &mut later), "", "nothing at work: nothing said");
}

#[test]
fn a_message_not_read_yet_is_taken_back_and_the_turn_works_on() {
    let tmp = tempfile::tempdir().unwrap();
    // (A server that takes the connection and never answers: the turn works, and reads nothing.)
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session =
        spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
    let send = |command| session.commands.send(command).unwrap();
    send(Command::Say { text: "work".into() });
    send(Command::Say { text: "and this".into() });
    send(Command::TakeBack);
    loop {
        let event = session.events.recv_timeout(std::time::Duration::from_secs(20)).expect("the event");
        assert!(!matches!(event, Event::TurnFinished { .. }), "{event:?}");
        if event == (Event::Unsent { message: None, text: "and this".into() }) {
            break;
        }
    }
    send(Command::Shutdown);
}

#[test]
fn a_stop_right_after_the_message_stops_its_turn_and_no_other() {
    let tmp = tempfile::tempdir().unwrap();
    // (A server that takes the connection and never answers.)
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session =
        spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
    let send = |command| session.commands.send(command).unwrap();
    // (With nothing at work, a stop is nobody's.)
    send(Command::Cancel);
    for _ in 0..20 {
        send(Command::Say { text: "work".into() });
        send(Command::Cancel);
        stopped(&session);
    }
    send(Command::Cancel);
    std::thread::sleep(std::time::Duration::from_millis(300));
    send(Command::Say { text: "work".into() });
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        !session.events.try_iter().any(|e| matches!(e, Event::TurnFinished { .. })),
        "the stop before it is not its own"
    );
    // (What was typed while it worked comes back, and starts nothing.)
    send(Command::Say { text: "and this".into() });
    send(Command::Cancel);
    let mut seen = Vec::new();
    while let Ok(event) = session.events.recv_timeout(std::time::Duration::from_millis(700)) {
        seen.push(event);
    }
    assert!(seen.contains(&Event::Unsent { message: None, text: "and this".into() }), "{seen:?}");
    assert_eq!(seen.iter().filter(|e| matches!(e, Event::TurnFinished { .. })).count(), 1);
    assert!(!seen.iter().any(|e| matches!(e, Event::TurnStarted { .. })), "{seen:?}");
    send(Command::Shutdown);
}

#[test]
fn a_question_asked_once_the_chat_is_shut_is_answered_no_and_does_not_wait() {
    let (channel, _events) = channel();
    channel.shut.store(true, Ordering::SeqCst);
    channel.answer_all(&Answer::No { say: None });
    assert_eq!(ask(&channel, 0).join().unwrap(), Answer::No { say: None });
    assert!(channel.waiting.lock().unwrap().is_empty());
}

#[test]
fn a_chat_that_is_shut_lets_go_of_all_it_held() {
    let tmp = tempfile::tempdir().unwrap();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session =
        spawn(crate::chat::setup_for_tests(tmp.path(), &format!("http://{}/v1", silent.local_addr().unwrap())));
    session.commands.send(Command::Say { text: "work".into() }).unwrap();
    session.commands.send(Command::Say { text: "and then this".into() }).unwrap();
    session.commands.send(Command::Shutdown).unwrap();
    // (Its events end: nothing keeps the channel, and the message that waited began no turn after the shutdown.)
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut started = 0;
    loop {
        match session.events.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
            Ok(Event::TurnStarted { .. }) => started += 1,
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the shut chat still holds its channel"),
        }
    }
    assert!(started <= 1, "{started} turns");
}
