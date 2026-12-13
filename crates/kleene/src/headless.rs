//! Running without the interactive UI: events printed as styled lines
//! (`kleene fix`, `kleene bench`) or as JSON lines (`kleene run --json`).

use crate::render::{self, Options};
use crate::term;
use kleene_core::agents::{AgentId, Agents};
use kleene_core::events::{Answer, Command, Event};
use kleene_core::{Io, Mode};
use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Prints what a run leaves in the scrollback. Questions are answered by the mode.
pub struct Printer {
    pub mode: Mode,
    pub quiet: bool,
    color: bool,
    /// The last question it was shown, which `answer` answers.
    asked: Option<Event>,
}

impl Printer {
    pub fn new(mode: Mode, quiet: bool) -> Printer {
        Printer { mode, quiet, color: io::stdout().is_terminal(), asked: None }
    }
}

impl Io for Printer {
    fn emit(&mut self, event: Event) {
        if matches!(event, Event::PermissionAsked { .. } | Event::PersonAsked { .. }) {
            self.asked = Some(event.clone());
        }
        if self.quiet {
            return;
        }
        let mut lines = render::event(&event, Options::default());
        if self.color
            && let Ok((columns, _)) = crossterm::terminal::size()
        {
            lines = render::wrap(&lines, usize::from(columns));
        }
        let mut out = io::stdout().lock();
        let _ = term::write_lines(&mut out, &lines, self.color);
        let _ = out.flush();
    }

    fn answer(&mut self, _: u64) -> Answer {
        match self.asked.take() {
            Some(event) => kleene_core::agents::headless_answer(self.mode, &event),
            None if self.mode == Mode::Auto => Answer::Yes,
            None => Answer::No { say: Some(kleene_core::agents::NOBODY_TO_ASK.into()) },
        }
    }

    fn mode(&mut self) -> Mode {
        self.mode
    }
}

/// Whether a session takes its next message after a turn that ended this
/// way: a person goes on after an unfinished turn, never after one that
/// could not run or was stopped.
fn goes_on(status: kleene_core::Status) -> bool {
    !matches!(status, kleene_core::Status::Failed | kleene_core::Status::Cancelled)
}

/// What a client typed on stdin while a JSON run goes on.
#[derive(Debug, PartialEq)]
enum Typed {
    /// An answer to question `id`; `agent` names the asker where two agents' questions share an id.
    Answer {
        agent: Option<AgentId>,
        id: u64,
        answer: Answer,
    },
    Cancel,
    /// Stdin ended: nobody answers from here on.
    End,
}

/// A line of stdin as a command of the run: an answer (with the optional
/// `"agent"` beside its `"id"`) or a cancel. Anything else is passed over.
fn typed(line: &str) -> Option<Typed> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let agent = value.get("agent").and_then(serde_json::Value::as_u64).and_then(|a| AgentId::try_from(a).ok());
    match serde_json::from_value::<Command>(value).ok()? {
        Command::Answer { id, answer } => Some(Typed::Answer { agent, id, answer }),
        Command::Cancel => Some(Typed::Cancel),
        _ => None,
    }
}

/// Reads the commands on a thread of its own, so that waiting for an answer
/// never stops the events of the other agents from being published.
fn read_commands(input: impl BufRead + Send + 'static) -> Receiver<Typed> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in input.lines() {
            let Ok(line) = line else { break };
            if let Some(command) = typed(&line)
                && send.send(command).is_err()
            {
                return;
            }
        }
        let _ = send.send(Typed::End);
    });
    receive
}

/// The questions published and not answered yet, oldest first, each with the agent that asked.
#[derive(Default)]
struct Questions {
    open: Vec<(AgentId, u64)>,
    /// Stdin ended: every question is refused at once.
    closed: bool,
}

impl Questions {
    /// The agent an answer to `id` goes to: the one named, else the one that
    /// asked first. The question is then answered. None: nobody waits for it.
    fn take(&mut self, agent: Option<AgentId>, id: u64) -> Option<AgentId> {
        let at = self.open.iter().position(|(from, q)| *q == id && agent.is_none_or(|a| a == *from))?;
        Some(self.open.remove(at).0)
    }
}

/// One event as a JSON line. Nested events are tagged with their agent and
/// the agent that started it, so a child's answer or completion cannot be
/// mistaken for the root's final result.
fn publish(
    out: &mut impl Write,
    root: AgentId,
    from: AgentId,
    parent: Option<AgentId>,
    event: &Event,
) -> io::Result<()> {
    let line = if from == root {
        serde_json::to_string(event)?
    } else {
        serde_json::json!({"type":"agent_event", "agent":from, "parent":parent, "event":event}).to_string()
    };
    writeln!(out, "{line}")?;
    out.flush()
}

fn refuse(agents: &Agents, questions: &mut Questions) {
    for (from, id) in questions.open.drain(..) {
        agents.send(from, Command::Answer { id, answer: Answer::No { say: None } });
    }
}

/// Runs the root's turn to its end: publishes every agent's events as they
/// come and hands each typed answer to the agent whose question it answers.
fn supervise(
    agents: &mut Agents,
    root: AgentId,
    mode: Mode,
    out: &mut impl Write,
    commands: &Receiver<Typed>,
    questions: &mut Questions,
) -> io::Result<kleene_core::RunResult> {
    loop {
        let events = agents.poll();
        for (from, event) in &events {
            let parent = agents.info(*from).and_then(|info| info.parent);
            publish(out, root, *from, parent, event)?;
            match event {
                Event::PermissionAsked { id, .. } if mode == Mode::Auto => {
                    // (A post or a push is not the mode's to answer.)
                    let answer = kleene_core::agents::headless_answer(mode, event);
                    agents.send(*from, Command::Answer { id: *id, answer });
                }
                Event::PermissionAsked { id, .. } | Event::PersonAsked { id, .. } => {
                    questions.open.push((*from, *id));
                }
                _ => {}
            }
        }
        let mut heard = false;
        loop {
            match commands.try_recv() {
                Ok(Typed::Answer { agent, id, answer }) => {
                    heard = true;
                    if let Some(to) = questions.take(agent, id) {
                        agents.send(to, Command::Answer { id, answer });
                    }
                }
                Ok(Typed::Cancel) => {
                    heard = true;
                    refuse(agents, questions);
                    agents.cancel(root);
                }
                Ok(Typed::End) | Err(TryRecvError::Disconnected) => {
                    questions.closed = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if questions.closed {
            refuse(agents, questions);
        }
        if let Some(result) = agents.last_result(root) {
            // (A question the turn left open is refused with it: kept, it took
            // the next turn's answer to a question of the same id, and the
            // agent that then asked went on waiting.)
            refuse(agents, questions);
            return Ok(result);
        }
        if events.is_empty() && !heard {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Prints every event as a JSON line; answers come as JSON commands on stdin,
/// read on their own thread. Each message of `then` is a further turn of the
/// same session, started when the turn before it ended; the result is the
/// last turn's. An event that could not be written ends the run with the error.
pub fn run_json(
    config: kleene_core::Config,
    flow: &str,
    task: &str,
    then: &[String],
) -> io::Result<kleene_core::RunResult> {
    let mode = config.mode;
    let shared = kleene_core::Shared::new(&config);
    let mut agents = Agents::new(config, shared);
    let root = agents.start(flow, task, None);
    let commands = read_commands(io::BufReader::new(io::stdin()));
    let mut questions = Questions::default();
    let mut out = io::stdout();
    let mut turns = then.iter();
    loop {
        let result = match supervise(&mut agents, root, mode, &mut out, &commands, &mut questions) {
            Ok(result) => result,
            Err(e) => {
                agents.cancel(root);
                return Err(e);
            }
        };
        match turns.next().filter(|_| goes_on(result.status)) {
            Some(next) => agents.run(root, flow, next),
            None => return Ok(result),
        }
    }
}

/// Runs a flow through the agents supervisor, so its units can run in
/// parallel; prints the run's own events and one line per unit. Each message
/// of `then` is a further turn of the same session; the result is the last turn's.
pub fn run(config: kleene_core::Config, flow: &str, task: &str, then: &[String]) -> kleene_core::RunResult {
    let mode = config.mode;
    let shared = kleene_core::Shared::new(&config);
    let mut agents = kleene_core::agents::Agents::new(config, shared);
    let root = agents.start(flow, task, None);
    let mut printer = Printer::new(mode, false);
    let mut turns = then.iter();
    loop {
        let mut show = |id: kleene_core::agents::AgentId, e: &Event| {
            if id == root {
                printer.emit(e.clone());
            } else if let Event::RunFinished { result } = e {
                let text = format!("unit {}: {}", result.flow, result.status.word());
                printer.emit(Event::Note { tone: kleene_core::events::Tone::Info, text });
            }
        };
        let answer = &mut |e: &Event| kleene_core::agents::headless_answer(mode, e);
        let result = agents.wait(root, &mut show, answer).unwrap_or_else(|| kleene_core::RunResult {
            stop: None,
            run: String::new(),
            flow: flow.to_string(),
            status: kleene_core::Status::Failed,
            reason: Some("the run ended without a result".into()),
            summary: String::new(),
            answer: String::new(),
            findings: None,
            checks: Vec::new(),
            patch: None,
            files_changed: Vec::new(),
            before: std::collections::BTreeMap::new(),
            stats: kleene_core::Stats::default(),
        });
        match turns.next().filter(|_| goes_on(result.status)) {
            Some(next) => agents.run(root, flow, next),
            None => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kleene_core::events::Tone;

    fn note() -> Event {
        Event::Note { tone: Tone::Info, text: "hello".into() }
    }

    #[test]
    fn an_answer_goes_to_the_agent_that_asked_and_two_agents_with_one_id_are_told_apart() {
        let mut questions = Questions::default();
        questions.open.extend([(2, 7), (3, 7), (3, 8)]);
        assert_eq!(questions.take(None, 8), Some(3));
        assert_eq!(questions.take(Some(3), 7), Some(3));
        assert_eq!(questions.take(None, 7), Some(2));
        assert_eq!(questions.take(None, 7), None, "an answered question takes no second answer");
        assert!(questions.open.is_empty());
    }

    #[test]
    fn a_typed_line_is_an_answer_with_its_agent_or_a_cancel_and_anything_else_is_passed_over() {
        assert_eq!(
            typed(r#"{"type":"answer","id":4,"answer":{"type":"yes"},"agent":2}"#),
            Some(Typed::Answer { agent: Some(2), id: 4, answer: Answer::Yes })
        );
        let plain = serde_json::to_string(&Command::Answer { id: 5, answer: Answer::No { say: None } }).unwrap();
        assert_eq!(typed(&plain), Some(Typed::Answer { agent: None, id: 5, answer: Answer::No { say: None } }));
        assert_eq!(typed(&serde_json::to_string(&Command::Cancel).unwrap()), Some(Typed::Cancel));
        assert_eq!(typed("not json"), None);
        assert_eq!(typed(r#"{"type":"start","flow":"fix","task":"x"}"#), None);
    }

    #[test]
    fn the_commands_are_read_on_their_own_thread_and_the_end_of_input_is_said() {
        let cancel = serde_json::to_string(&Command::Cancel).unwrap();
        let commands = read_commands(io::Cursor::new(format!("noise\n{cancel}\n")));
        let wait = std::time::Duration::from_secs(10);
        assert_eq!(commands.recv_timeout(wait), Ok(Typed::Cancel));
        assert_eq!(commands.recv_timeout(wait), Ok(Typed::End));
    }

    #[test]
    fn a_nested_event_names_the_agent_that_started_it_and_the_roots_own_event_is_bare() {
        let mut out = Vec::new();
        publish(&mut out, 1, 1, None, &note()).unwrap();
        publish(&mut out, 1, 3, Some(2), &note()).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0], serde_json::to_value(note()).unwrap());
        assert_eq!(lines[1]["type"], "agent_event");
        assert_eq!((lines[1]["agent"].as_u64(), lines[1]["parent"].as_u64()), (Some(3), Some(2)));
        assert_eq!(lines[1]["event"], serde_json::to_value(note()).unwrap());
    }

    #[test]
    fn a_question_the_turn_left_open_is_refused_with_it_and_takes_no_answer_of_the_next_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let config = kleene_core::Config {
            general_agent: true,
            choose_by_model: true,
            root: root.into(),
            languages: std::sync::Arc::new(kleene_core::languages::Registry::default()),
            endpoint: kleene_core::Endpoint { base_url: "http://127.0.0.1:9/v1".into(), model: "test".into() },
            effort: kleene_core::model::Effort::Medium,
            budget: kleene_core::budget::Budget::default(),
            limits: kleene_core::Limits::default(),
            memory: kleene_core::memory::MemoryDirs::for_project(&root.join("home"), root),
            flow_dirs: Vec::new(),
            runs_dir: None,
            sessions_dir: None,
            command_dirs: Vec::new(),
            settings_files: Vec::new(),
            check: None,
            protect: Vec::new(),
            mode: Mode::Ask,
            instructions: Vec::new(),
            sandbox: None,
            samples: None,
            scratch_dir: None,
            web: false,
            replay_reasoning: false,
            max_agents: 1,
            reviewer: None,
            split: kleene_core::config::SplitConfig::default(),
        };
        let shared = kleene_core::Shared::new(&config);
        let mut agents = Agents::new(config, shared);
        // (A flow there is none of: the turn ends at once, with nothing asked of a model.)
        let main = agents.start("kleene-test-no-such-flow", "x", None);
        let child = agents.add("child", Some(main));
        let (_stdin, commands) = std::sync::mpsc::channel();
        let mut questions = Questions::default();
        questions.open.push((child, 1));
        let result = supervise(&mut agents, main, Mode::Ask, &mut Vec::new(), &commands, &mut questions).unwrap();
        assert_eq!(result.status, kleene_core::Status::Failed);
        assert_eq!(questions.take(None, 1), None, "the next turn's answer to id 1 is not the child's");
    }

    struct Full;

    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("no space left"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Unflushed;

    impl Write for Unflushed {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("no space left"))
        }
    }

    #[test]
    fn an_event_that_could_not_be_written_or_flushed_is_an_error_for_the_root_and_for_a_nested_agent() {
        for from in [1, 2] {
            assert!(publish(&mut Full, 1, from, Some(1), &note()).is_err());
            assert!(publish(&mut Unflushed, 1, from, Some(1), &note()).is_err());
        }
    }
}
