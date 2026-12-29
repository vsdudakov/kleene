//! Claude Code and Codex as models: `claude -p` and `codex exec`, the
//! terminal agents run headless under the person's own login, one process a
//! call. The agent is used as a model only. Its own tools are off (Claude), or
//! those that can be are (Codex, in a read-only sandbox in an empty directory: [`codex`]); the step's
//! tools are offered to it by a server of this process ([`stub`]), so it
//! calls them as its own. A call it makes is read from its output and the
//! process is ended: the engine runs the tool, as with any model, and asks
//! again with the result in the transcript.
//!
//! A model is named `claude`, `codex` or `cursor`, with the agent's own model after a
//! colon where one is wanted: `claude:opus`, `codex:gpt-5.2`, `cursor:claude-opus-5-5-high`; `claude:default` is
//! the one the agent picks itself (for Cursor, its own Auto). (`claude` and `claude:auto` choose by the request:
//! [`super::auto`].) Cursor's agent has its own tools left out by `--allowed-tools`. (The one use of an agent's own
//! tool is a search of the web where the person's Chrome is not, in a run of its own: [`search`].)
//! Checked with Claude Code 2.1.346, codex-cli 0.176.0 and cursor-agent 2026.12.15-99da7c2.
//!
//! Where things are: what differs between the agents is the trait [`agent::Agent`], implemented by each in a
//! file of its own ([`claude`], [`codex`], [`cursor`]); this file is what they share, the model and its call made
//! by one process. [`transcript`] writes the conversation for them, [`pipes`] starts their programs, [`live`]
//! keeps one working across a step's tool calls, [`plan`] asks what is left of the person's plan.

mod agent;
mod claude;
mod codex;
mod cursor;
mod live;
mod pipes;
pub mod plan;
pub mod search;
pub(crate) mod stub;
mod transcript;

use super::{Delta, Effort, Model, ModelError, Reply, Request, Usage};
use crate::interrupt::Interrupt;
use agent::{Agent, Call};
use pipes::Pipes;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use transcript::{fit_history, mcp_tools, transcript};

/// The server the step's tools are offered under, as the agents name it.
const SERVER: &str = "kleene";
/// The member an answer is put in when its form is not an object and the agent takes an object alone.
const ANSWER: &str = "answer";
const POLL: Duration = Duration::from_millis(25);
/// How long an agent's program may say nothing while its answer is waited for. (Its own stream says something at
/// every step of its work: one that hangs, on its network or its sign-in, held its turn for ever, and a background
/// agent's place among those at work with it.)
const SILENT: Duration = Duration::from_mins(15);

/// How a call ends whose program said nothing for `silence`: as a dropped connection, to be asked again.
fn fell_silent(silence: Duration) -> ModelError {
    ModelError::Stream(format!("the agent's program said nothing for {}s and was stopped", silence.as_secs()))
}

/// Which agent answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cli {
    Claude,
    Codex,
    Cursor,
}

impl Cli {
    /// What this agent does in its own way.
    fn agent(self) -> &'static dyn Agent {
        match self {
            Cli::Claude => &claude::ClaudeCode,
            Cli::Codex => &codex::CodexExec,
            Cli::Cursor => &cursor::CursorAgent,
        }
    }

    /// The program's name, as it is run.
    fn program(self) -> &'static str {
        self.agent().program()
    }
}

/// `claude`, `claude:<model>`, `codex`, `codex:<model>`, `cursor`, `cursor:<model>`; any other name is
/// not an agent's (the endpoint's own model).
pub fn parse(name: &str) -> Option<(Cli, Option<&str>)> {
    let (agent, model) = match name.split_once(':') {
        Some((agent, model)) => (agent, Some(model.trim()).filter(|m| !m.is_empty())),
        None => (name, None),
    };
    match agent.trim() {
        "claude" => Some((Cli::Claude, model)),
        "codex" => Some((Cli::Codex, model)),
        "cursor" => Some((Cli::Cursor, model)),
        _ => None,
    }
}

pub struct CliModel {
    agent: &'static dyn Agent,
    name: String,
    model: Option<String>,
    program: PathBuf,
    /// What the agent adds to every call of its own (its instructions, its tools), in prompt tokens: learned
    /// from the calls whose usage it told, for those it did not (see [`CliModel::account`]).
    overhead: std::sync::Mutex<Option<u64>>,
    /// Codex's turns kept alive between the calls of a step's work ([`live`]).
    sessions: live::Sessions,
    /// Every call its own process, as before sessions (`KLEENE_CODEX_ONE_SHOT=1`; a recorded agent's test).
    one_shot: bool,
    /// How long its program may say nothing ([`SILENT`]).
    silence: Duration,
}

impl CliModel {
    /// The model `name` names ([`parse`]), run by the agent's program on `PATH`.
    pub fn new(name: &str) -> Option<CliModel> {
        let (cli, model) = parse(name)?;
        Some(CliModel {
            agent: cli.agent(),
            name: name.trim().to_string(),
            model: model.filter(|m| *m != "default").map(String::from),
            program: cli.program().into(),
            overhead: std::sync::Mutex::new(None),
            sessions: live::Sessions::default(),
            one_shot: std::env::var("KLEENE_CODEX_ONE_SHOT").is_ok_and(|v| v == "1"),
            silence: SILENT,
        })
    }

    /// Another time its program may say nothing (a test's).
    #[cfg(test)]
    pub(crate) fn with_silence(mut self, silence: Duration) -> CliModel {
        self.silence = silence;
        self
    }

    /// Another program in the agent's place (a recorded one, in a test).
    pub fn with_program(mut self, program: impl Into<PathBuf>) -> CliModel {
        self.program = program.into();
        self
    }

    /// Every call made by a process of its own, never a session.
    pub fn one_shot(mut self) -> CliModel {
        self.one_shot = true;
        self
    }

    /// The agent's version, where it is installed and runs.
    pub fn version(&self) -> Result<String, ModelError> {
        let mut cmd = Command::new(&self.program);
        let out =
            cmd.arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| self.missing(&e))?;
        if !out.status.success() {
            return Err(ModelError::Server(format!("`{} --version` failed", self.program.display())));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The error for a CLI that cannot be run, with how to install it and sign in.
    fn missing(&self, error: &std::io::Error) -> ModelError {
        ModelError::Unreachable(format!(
            "cannot run `{}` ({error}): install it and sign in (`{} login`)",
            self.program.display(),
            self.agent.program()
        ))
    }

    /// The names of its usual models, for a list of models to offer.
    pub fn usual_models(&self) -> &'static [&'static str] {
        self.agent.usual_models()
    }

    /// Where it answers, as the person is told, its `version` with it: `claude -p (2.1.346)`.
    pub fn place(&self, version: &str) -> String {
        format!("{} ({version})", self.agent.headless())
    }

    /// The program started for one call: the agent's own options, then what all of them share.
    fn command(
        &self,
        request: &Request<'_>,
        system: &str,
        port: Option<u16>,
        dir: &std::path::Path,
        pictures: &[Vec<PathBuf>],
    ) -> Command {
        let mut cmd = Command::new(&self.program);
        self.agent.flags(&mut cmd, &Call { request, system, model: self.model.as_deref(), port, dir, pictures });
        cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        crate::process::own_group(&mut cmd);
        cmd
    }

    /// The call's usage, told or counted. An agent ended at its first tool call (as kleene ends it, to run the
    /// tool itself) never says its usage, which it says only at the end of its turn: such a call is counted
    /// here — the transcript and tools sent, plus what the agent adds of its own, learned from the calls that
    /// did say — and marked as counted.
    fn account(&self, reply: &mut Reply, request: &Request<'_>) {
        let sent = crate::budget::estimate_tokens(&serde_json::to_string(request.messages).unwrap_or_default())
            + crate::budget::estimate_tokens(&request.tools.to_string());
        let sent = sent as u64;
        let mut overhead = self.overhead.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match reply.usage {
            Some(told) if told.prompt > 0 => {
                *overhead = Some(told.prompt.saturating_sub(sent));
            }
            _ => {
                let mut said = reply.content.clone();
                for call in &reply.tool_calls {
                    said.push_str(&call.name);
                    said.push_str(&call.arguments);
                }
                reply.usage = Some(Usage {
                    // (Before any call said, what an empty request costs Codex 0.176 and Claude Code 2.1.)
                    prompt: sent + overhead.unwrap_or(12_000),
                    completion: crate::budget::estimate_tokens(&said) as u64,
                    cached: None,
                    estimated: true,
                    cost_usd: reply.usage.and_then(|told| told.cost_usd),
                });
            }
        }
    }
}

/// A directory with nothing in it for the agent to stand in. (Not in kleene's scratch folder: an agent reads the
/// instructions and settings of the folders above its own, and a command may leave an `AGENTS.md` or a `.git` there.)
fn nowhere() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix("kleene-model-").tempdir()
}

impl Model for CliModel {
    fn name(&self) -> &str {
        &self.name
    }

    /// (Claude Code 2.1.347 says yes to a new effort sent to it within a turn, and goes on at the old one.)
    fn turn_effort(&self) -> Option<Effort> {
        (!self.one_shot).then_some(Effort::Medium)
    }

    fn tells_cost(&self) -> Option<bool> {
        Some(self.agent.tells_cost())
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        if interrupt.is_raised() {
            return Ok(Reply { interrupted: true, ..Reply::default() });
        }
        let local = |e: std::io::Error| ModelError::Server(format!("cannot prepare the call: {e}"));
        let tools = mcp_tools(request.tools);
        // (The agent working with tools goes on in one turn across the calls: its context and cache stay.)
        if request.schema.is_none() && !tools.is_empty() && !self.one_shot {
            return self.complete_live(request, tools, interrupt, on);
        }
        let agent = self.agent;
        let (system, mut pieces, mut pictures) = transcript(request, agent.prefix());
        fit_history(agent, request, &system, &mut pieces, &mut pictures)?;
        let offered = if tools.is_empty() { None } else { Some(stub::serve(tools).map_err(local)?) };
        let dir = nowhere().map_err(local)?;
        let port = offered.as_ref().map(stub::Stub::port);
        agent.write_files(dir.path(), request.schema.map(|(_, schema)| schema), port).map_err(local)?;
        let mut child =
            self.command(request, &system, port, dir.path(), &pictures).spawn().map_err(|e| self.missing(&e))?;
        let group = child.id();
        // (In a group of its own, it would outlive a kleene that ends while it answers.)
        let _at_work = crate::process::AtWork::new(group);
        let input = agent.input(&system, request.tools, &pieces, &pictures, request.schema);
        let Pipes { said, lines, writer, .. } = pipes::pipe(&mut child, input, false);
        let mut output = agent.output_of_call();
        let mut heard = Instant::now();
        let outcome = loop {
            if interrupt.is_raised() {
                break Ok(true);
            }
            match lines.recv_timeout(POLL) {
                Ok(line) => {
                    heard = Instant::now();
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match output.event(&event, on) {
                        Ok(true) => break Ok(false),
                        Ok(false) => {}
                        Err(e) => break Err(e),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if output.batch_over() {
                        break Ok(false);
                    }
                    if heard.elapsed() >= self.silence {
                        break Err(fell_silent(self.silence));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) if output.whole() => break Ok(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // (What it wrote on its way out says why.)
                    let last = pipes::last_words(&mut child, group, &said);
                    break Err(output.ended(&output.error().unwrap_or(last)));
                }
            }
        };
        crate::process::kill_group(group, &mut child);
        let _ = writer.join();
        agent.left(dir.path());
        let interrupted = outcome?;
        let mut reply = output.reply();
        if let Some((_, schema)) = request.schema {
            reply.content = agent.shaped(std::mem::take(&mut reply.content), schema);
        }
        self.account(&mut reply, request);
        reply.interrupted = interrupted;
        if reply.finish.is_none() && !interrupted {
            reply.finish = Some(if reply.tool_calls.is_empty() { "stop" } else { "tool_calls" }.into());
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests;
