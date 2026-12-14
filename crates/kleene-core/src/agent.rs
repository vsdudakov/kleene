//! The agent: the loop of one turn.
//!
//! ```text
//!   the person's message
//!          │
//!          ▼
//!   ┌─► ask the model ──── it answers in words ──► the turn ends: Done
//!   │      │
//!   │      │ it calls tools
//!   │      ▼
//!   │   each call: the gate, then the tool ──── the person said no, or nobody could ──► Stopped
//!   │      │
//!   └──────┘ the results go back to the model
//! ```
//!
//! Two safety limits only stop; they never send the work anywhere else:
//! - the same call made again and again is not run again: the model is told so;
//! - past [`MOST_STEPS`] model calls the model is asked, without tools, to say what it did and what remains.

use crate::conversation::Conversation;
use crate::events::{Event, Phase, Stats, Status, Stop, Tone, TurnResult};
use crate::frontend::Frontend;
use crate::gate::{Permissions, TurnGate};
use crate::model::{Delta, Effort, Model, ModelError, Reply, Request};
use crate::tools::{Place, Toolbox, View};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most model calls of one turn.
pub const MOST_STEPS: u32 = 150;
/// One call made this many times running is not run again.
const SAME_CALL: usize = 3;
/// How long to wait before asking again after the connection to the model dropped.
const RETRIES: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(10), Duration::from_secs(30)];
/// A progress event every this many streamed tokens.
const PROGRESS_EVERY: u64 = 32;

/// One agent: the main one, or one in the background. What it works with is the same for each of its turns.
pub struct Agent {
    pub model: Arc<dyn Model>,
    pub effort: Effort,
    /// The most tokens one reply may take.
    pub max_tokens: u32,
    /// Whether a reply's reasoning goes back into the history (some models continue from it).
    pub replay_reasoning: bool,
    pub tools: Toolbox,
    pub place: Place,
    pub permissions: Arc<Mutex<Permissions>>,
}

impl Agent {
    /// One turn: works on `message` until the model answers in words, or the turn stops.
    pub fn turn(&mut self, conversation: &mut Conversation, message: &str, frontend: &dyn Frontend) -> TurnResult {
        let turn = Turn::new();
        frontend.emit(Event::TurnStarted { turn: turn.id.clone() });
        conversation.push_user(message);
        self.place.request = message.to_string();
        let mut turn = turn;
        let (status, stop, reason) = self.work(conversation, frontend, &mut turn);
        let result = TurnResult {
            turn: turn.id,
            status,
            stop,
            reason,
            answer: conversation.last_answer().to_string(),
            files_changed: turn.changed,
            stats: Stats { elapsed_ms: turn.started.elapsed().as_millis() as u64, ..turn.stats },
        };
        frontend.emit(Event::TurnFinished { result: result.clone() });
        result
    }

    fn work(
        &mut self,
        conversation: &mut Conversation,
        frontend: &dyn Frontend,
        turn: &mut Turn,
    ) -> (Status, Option<Stop>, Option<String>) {
        let interrupt = self.place.interrupt.clone();
        let permissions = Arc::clone(&self.permissions);
        let mut gate = TurnGate::new(&permissions, frontend, self.place.root.clone(), interrupt.clone());
        loop {
            if interrupt.is_raised() {
                return (Status::Stopped, Some(Stop::Cancelled), Some("The person stopped it.".into()));
            }
            for said in frontend.said() {
                // (What the person adds is their request too.)
                self.place.request.push_str(&format!("\n\n{said}"));
                conversation.push_user(&said);
            }
            let last = turn.stats.model_calls + 1 >= MOST_STEPS;
            if last {
                conversation.push_user("Stop here: say what you did and what remains. No tool calls.");
            }
            conversation.compact(&self.place.budget);
            self.tools.recall(conversation.messages());
            let reply = match self.ask(conversation, !last, frontend, turn) {
                Ok(reply) => reply,
                Err(e) if interrupt.is_raised() => {
                    return (Status::Stopped, Some(Stop::Cancelled), Some(format!("The person stopped it ({e}).")));
                }
                // (The error's own words: a dropped connection is told apart by them, as no failure of the work.)
                Err(e) => return (Status::Failed, None, Some(e.to_string())),
            };
            conversation.push_reply(&reply, self.replay_reasoning && !reply.tool_calls.is_empty());
            if last {
                return (Status::Stopped, Some(Stop::Limit), Some(format!("{MOST_STEPS} model calls")));
            }
            if reply.tool_calls.is_empty() {
                return (Status::Done, None, None);
            }
            turn.stumbled = false;
            for call in &reply.tool_calls {
                // (Stopped by the person or by the gate: the calls after it in the same reply are not run.)
                let content = if gate.stop.is_some() || self.place.interrupt.is_raised() {
                    "Not run: the turn stopped before it.".to_string()
                } else {
                    self.call(&call.name, &call.args(), &mut gate, frontend, turn)
                };
                conversation.push_tool(&call.id, &content);
            }
            if let Some(stop) = gate.stop {
                return (Status::Stopped, Some(stop), Some(stop_reason(stop).into()));
            }
        }
    }

    /// One model call, streamed: its progress, its reasoning and its words go to the frontend.
    fn ask(
        &self,
        conversation: &Conversation,
        with_tools: bool,
        frontend: &dyn Frontend,
        turn: &mut Turn,
    ) -> Result<Reply, ModelError> {
        let tools = if with_tools { self.tools.schemas() } else { Value::Array(Vec::new()) };
        // (`auto`: the turn's first step and the one after a failed call are thought through, the rest quickly.)
        let effort = self.effort.at_step(turn.stats.model_calls == 0 || turn.stumbled);
        let request = Request {
            messages: conversation.messages(),
            tools: &tools,
            effort,
            max_tokens: self.max_tokens,
            require_tool: false,
            schema: None,
        };
        frontend.emit(Event::ModelStarted { effort });
        let started = Instant::now();
        let mut attempt = 0;
        let (reply, first_token) = loop {
            let (mut tokens, mut phase, mut first_token) = (0u64, Phase::Thinking, None);
            let reply = self.model.complete(&request, &self.place.interrupt, &mut |delta| {
                tokens += 1;
                first_token.get_or_insert_with(Instant::now);
                let now = match delta {
                    Delta::Reasoning(_) => Phase::Thinking,
                    Delta::Text(_) => Phase::Writing,
                    Delta::Tool(_) => Phase::Calling,
                };
                if now != phase || tokens.is_multiple_of(PROGRESS_EVERY) {
                    phase = now;
                    frontend.emit(Event::ModelProgress { phase, tokens });
                }
            });
            let dropped = matches!(&reply, Err(ModelError::Stream(_) | ModelError::Unreachable(_)));
            if !dropped || attempt == RETRIES.len() || self.place.interrupt.is_raised() {
                break (reply?, first_token);
            }
            let wait = RETRIES[attempt];
            attempt += 1;
            frontend.emit(Event::Note {
                tone: Tone::Warning,
                text: format!("The connection to the model dropped: asking again in {}s.", wait.as_secs()),
            });
            std::thread::sleep(wait);
        };
        let ms = started.elapsed().as_millis() as u64;
        turn.stats.model_calls += 1;
        if let Some(usage) = &reply.usage {
            turn.stats.tokens_sent += usage.prompt;
            turn.stats.tokens_received += usage.completion;
            let ttft_ms = first_token.map_or(ms, |t| t.duration_since(started).as_millis() as u64);
            frontend.emit(Event::ModelUsage {
                ttft_ms,
                ms,
                prompt: usage.prompt,
                cached: usage.cached,
                completion: usage.completion,
            });
        }
        if !reply.reasoning.trim().is_empty() {
            frontend.emit(Event::Thought { text: reply.reasoning.clone(), seconds: ms as f64 / 1000.0 });
        }
        if !reply.content.trim().is_empty() {
            frontend.emit(Event::Answer { text: reply.content.clone() });
        }
        Ok(reply)
    }

    /// One tool call: what the model is told of it.
    fn call(
        &mut self,
        name: &str,
        args: &Value,
        gate: &mut TurnGate<'_>,
        frontend: &dyn Frontend,
        turn: &mut Turn,
    ) -> String {
        let title = self.tools.title(name, args);
        let key = format!("{name} {args}");
        turn.recent.push(key.clone());
        if turn.recent.len() > SAME_CALL {
            turn.recent.remove(0);
        }
        if turn.recent.len() == SAME_CALL && turn.recent.iter().all(|k| *k == key) {
            return "Not run: you made this very call several times running, and its result is above. \
                    Do something else, or answer."
                .into();
        }
        frontend.emit(Event::ToolStarted { title: title.clone() });
        (self.place.model, self.place.effort) = (self.model.name().to_string(), self.effort.at_step(true));
        let outcome = self.tools.call(name, args, gate, &self.place, frontend);
        turn.stats.tool_calls += 1;
        turn.stumbled |= !outcome.ok;
        if let View::Diff(diff) = &outcome.view
            && outcome.ok
            && !turn.changed.contains(&diff.path)
        {
            turn.changed.push(diff.path.clone());
        }
        frontend.emit(Event::ToolFinished { title, ok: outcome.ok, view: outcome.view });
        outcome.for_model
    }
}

/// What one turn keeps while it works.
struct Turn {
    id: String,
    started: Instant,
    stats: Stats,
    /// Files changed by the file tools.
    changed: Vec<String>,
    /// The last calls, to see one made again and again.
    recent: Vec<String>,
    /// A call of the last step failed: the next step is thought through (`auto`).
    stumbled: bool,
}

impl Turn {
    fn new() -> Turn {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Turn {
            id: format!("{now}-{}-{n}", std::process::id()),
            started: Instant::now(),
            stats: Stats::default(),
            changed: Vec::new(),
            recent: Vec::new(),
            stumbled: false,
        }
    }
}

fn stop_reason(stop: Stop) -> &'static str {
    match stop {
        Stop::Limit => "the turn's limit of model calls",
        Stop::Refused => "the person said no",
        Stop::Cancelled => "the person stopped it",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::Budget;
    use crate::events::{Answer, Mode};
    use crate::frontend::Question;
    use crate::interrupt::Interrupt;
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
        fn complete(
            &self,
            _: &Request<'_>,
            _: &crate::Interrupt,
            _: &mut dyn FnMut(&Delta),
        ) -> Result<Reply, ModelError> {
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
            tools: Toolbox::new(vec![Box::new(Read), Box::new(Write), Box::new(Shell { sandbox: None })]),
            place: Place {
                root: root.into(),
                interrupt: Interrupt::default(),
                budget: Budget::default(),
                model: String::new(),
                effort: crate::model::Effort::Medium,
                request: String::new(),
            },
            permissions: Arc::new(Mutex::new(Permissions::default())),
        }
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
                Event::ModelStarted { effort } => Some(*effort),
                _ => None,
            })
            .collect();
        // (First; after the read that failed; after a write and a read that went well.)
        assert_eq!(efforts, [Effort::Medium, Effort::Medium, Effort::Low, Effort::Low]);
    }

    #[test]
    fn a_bare_no_stops_the_turn_and_the_calls_after_it_never_run() {
        let tmp = tempfile::tempdir().unwrap();
        let replies = vec![calls(&[
            ("shell", serde_json::json!({"command": "touch one"})),
            ("shell", serde_json::json!({"command": "touch two"})),
        ])];
        let person = Person { mode: Mode::Ask, answer: Answer::No { say: None }, events: M::new(Vec::new()) };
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
            Mode::Ask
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
}
