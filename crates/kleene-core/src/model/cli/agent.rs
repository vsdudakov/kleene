//! What differs between the agents' programs, as a trait each of them implements in a file of its own
//! ([`super::claude`], [`super::codex`], [`super::cursor`]): how it is started, how it is given the conversation,
//! how its output is read. The rest of this folder asks the trait and never which agent it is, so another agent
//! is another file, and its name in [`super::Cli`].

use super::plan::Limit;
use super::search::Heard;
use super::transcript::stream_error;
use crate::model::{Delta, ModelError, Reply, Request};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// One call of an agent as a model: what its options are made of.
pub(super) struct Call<'a> {
    pub request: &'a Request<'a>,
    pub system: &'a str,
    /// The agent's own model; none for the one it picks itself.
    pub model: Option<&'a str>,
    /// Where kleene's server offers the step's tools; none with no tools.
    pub port: Option<u16>,
    /// The empty folder the program stands in.
    pub dir: &'a Path,
    /// The pictures of the conversation, beside the piece that names each.
    pub pictures: &'a [Vec<PathBuf>],
}

/// An agent's program: what each of them does in its own way.
pub(super) trait Agent: Sync {
    /// Its program on `PATH`.
    fn program(&self) -> &'static str;

    /// How it is run headless, as the person is told where a model answers: `claude -p`.
    fn headless(&self) -> &'static str;

    /// The names of its models a list of models offers.
    fn usual_models(&self) -> &'static [&'static str];

    /// Its options for one call as a model: its own tools off, kleene's server made known to it, none of the
    /// person's settings.
    fn flags(&self, cmd: &mut Command, call: &Call<'_>);

    /// The files it reads from its folder `dir` in a call of its own, written before it starts: the form of the
    /// answer (`schema`), kleene's server at `port`.
    fn write_files(&self, _dir: &Path, _schema: Option<&Value>, _port: Option<u16>) -> std::io::Result<()> {
        Ok(())
    }

    /// Its options for a session whose calls kleene's server at `port` holds, and that server made known to it. (Its
    /// calls wait on the engine, which may run a long check or ask the person: no limit of the agent's. They are
    /// kleene's to allow, by its own gate when it runs them: the agent is not to refuse or cancel them for want of
    /// someone to approve them, as it does headless.)
    fn prepare(&self, cmd: &mut Command, dir: &Path, port: u16) -> std::io::Result<()>;

    /// What its name for a tool of kleene's has before the tool's own, written so in the transcript's calls.
    fn prefix(&self) -> &'static str {
        ""
    }

    /// How long it is given, after a call of a tool that only reads, to make the others it makes at once.
    fn gathers(&self) -> Duration {
        Duration::ZERO
    }

    /// The conversation as it is given at its start, with the form its answer must have (`schema`) where it is
    /// told that in its input.
    fn input(
        &self,
        system: &str,
        tools: &Value,
        pieces: &[String],
        pictures: &[Vec<PathBuf>],
        schema: Option<(&str, &Value)>,
    ) -> String;

    /// The characters it is given besides the conversation's pieces: what is left of the model's context is the
    /// conversation's.
    fn fixed_size(&self, system: &str, request: &Request<'_>) -> usize {
        system.chars().count()
            + request.tools.to_string().chars().count()
            + request.schema.map_or(0, |(_, schema)| schema.to_string().chars().count())
    }

    /// The most characters of a conversation it takes, where it has a limit of its own.
    fn most_input(&self) -> Option<usize> {
        None
    }

    /// What was said after its turn ended, as its running process takes it; none when it takes nothing more, and
    /// the turn after is a new process's.
    fn further(&self, _pieces: &[String], _pictures: &[Vec<PathBuf>]) -> Option<String> {
        None
    }

    /// How long it waits for a call's result, where it has a limit of its own.
    fn patience(&self) -> Option<Duration> {
        None
    }

    /// It passes the pictures of a call's result to its model.
    fn sees_pictures(&self) -> bool;

    /// It says the tokens of each of its model's calls; another says them once, at the end of its turn, and its
    /// replies before that are counted here.
    fn counts_each_call(&self) -> bool {
        false
    }

    /// It says what its turn cost in dollars; another says tokens alone.
    fn tells_cost(&self) -> bool {
        false
    }

    /// The reading of its output in a call of its own, to its model's first answer.
    fn output_of_call(&self) -> Box<dyn Output>;

    /// The reading of one of its replies in a session.
    fn output_of_turn(&self) -> Box<dyn Output>;

    /// Its answer in the form `schema` as the step reads it: out of what the agent needed it put in.
    fn shaped(&self, answer: String, schema: &Value) -> String;

    /// Its process has ended, and `dir` was its folder.
    fn left(&self, _dir: &Path) {}

    /// Its options for a search of the web ([`super::search`]): its own search on and nothing else of its own,
    /// asked of `model`; and what it reads from its folder `dir`.
    fn search_flags(&self, cmd: &mut Command, model: Option<&str>, dir: &Path) -> std::io::Result<()>;

    /// The request for a search, `asked`, as it is given it.
    fn search_input(&self, asked: String) -> String {
        asked
    }

    /// Takes one line of its output in a search; true when its answer is whole.
    fn search_event(&self, event: &Value, heard: &mut Heard) -> Result<bool, String>;

    /// Its options to be asked what is left of the person's plan ([`super::plan`]), and the messages that ask it;
    /// none when no way to ask it is known.
    fn limits_asked(&self, _cmd: &mut Command) -> Option<Vec<Value>> {
        None
    }

    /// This line of its output is its answer to [`Agent::limits_asked`].
    fn tells_limits(&self, _said: &Value) -> bool {
        false
    }

    /// The limits that answer tells; none when it does not tell them.
    fn limits(&self, _said: &Value) -> Option<Vec<Limit>> {
        None
    }
}

/// An agent's output as it is read: to its model's answer in a call of its own, to its next calls or the end of
/// its turn in a session.
pub(super) trait Output {
    /// One line of its output; true when what is read for is whole.
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(&Delta)) -> Result<bool, ModelError>;

    /// How many calls of kleene's tools its last model call made, once that call has ended; none when it does not
    /// say.
    fn called(&self) -> Option<usize> {
        None
    }

    /// Its answer came whole, though it ended before it said what the answer cost.
    fn whole(&self) -> bool {
        false
    }

    /// It made its calls and has made no other for a while: its answer was those.
    fn batch_over(&self) -> bool {
        false
    }

    /// The error it told of, the reason when it then ends with no answer.
    fn error(&self) -> Option<String> {
        None
    }

    /// The failure its process ended with, `why` being its last words.
    fn ended(&self, why: &str) -> ModelError {
        stream_error(why)
    }

    /// What it said: its words, the tokens it told, and `length` as the finish of a reply cut at the limit.
    fn reply(self: Box<Self>) -> Reply;
}
