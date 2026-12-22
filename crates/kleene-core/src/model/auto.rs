//! `claude:auto`, `codex:auto` and `cursor:auto`: the agent's model chosen by the request, one for a whole turn.
//!
//! A quick model is asked one short question before the turn: how hard is this request? The turn is then the
//! work of the model for that level. One model a turn, never one a step: Claude Code and Codex work through a
//! turn in one process ([`super::cli`]), and another model would have to read the conversation anew.
//!
//! The models are in pools of like strength ([`Pools`]): light, medium, heavy. A model that refuses the call (the
//! plan has none of it left, or never had it) is passed over for the next of its pool, then of a stronger one, and
//! left alone for a while.
//!
//! A model that failed at the work ([`crate::trouble`]) gives way too, in the next turn: until that work is done, a
//! request of its level or above goes to a stronger model than the one that failed last.

use super::cli::{self, Cli, CliModel};
use super::{Delta, Effort, ForTurn, Model, ModelError, Reply, Request, Usage};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An agent's models in pools of like strength, the weakest pool first; the pool each of [`LEVELS`] is worked by;
/// and the agent's own default, for when none of the names is served any more. A model that refuses gives way to
/// the next of its pool, then of the stronger pools, then of the weaker. The first of the weakest pool that has not
/// refused lately judges the requests.
struct Pools {
    models: &'static [&'static [&'static str]],
    levels: [usize; 4],
    default: &'static str,
}

const CLAUDE: Pools = Pools {
    models: &[&["claude:haiku"], &["claude:sonnet"], &["claude:opus"], &["claude:fable"]],
    levels: [0, 1, 2, 3],
    default: "claude:default",
};
/// (The names are of Codex's catalog, `codex debug models`. Luna, the cheapest, is left out: asked where something is
/// in the project it says "I'll look" and ends its turn there, one time in four at `low`, and at `medium` too.)
const CODEX: Pools = Pools {
    models: &[&["codex:gpt-6.2-sol"], &["codex:gpt-6.3-astra"]],
    levels: [0, 0, 1, 1],
    default: "codex:default",
};
/// (Of `cursor-agent --list-models`: a model of each provider in each pool, the effort in its name. Composer is left
/// out: it wrote its calls as text of its answer, not as calls.)
const CURSOR: Pools = Pools {
    models: &[
        &["cursor:claude-haiku-5-5-low", "cursor:gpt-6.2-sol-low", "cursor:gemini-3.8-flash-low"],
        &["cursor:claude-sonnet-5-5-medium", "cursor:gpt-6.2-sol-medium", "cursor:gemini-4-neon-medium"],
        &["cursor:claude-opus-5-5-high", "cursor:gpt-6.3-astra-high", "cursor:gemini-4-neon-high"],
    ],
    levels: [0, 1, 2, 2],
    default: "cursor:default",
};

const LEVELS: [&str; 4] = ["small", "usual", "hard", "hardest"];
/// What the effort `auto` is at each of them.
const EFFORTS: [Effort; 4] = [Effort::Low, Effort::Medium, Effort::Medium, Effort::High];
/// The level of a request that could not be judged.
const USUAL: usize = 1;
/// How long a model that refused a call is not asked again.
const REST: Duration = Duration::from_secs(600);
/// How much of the request, and of what was said before it, is shown to judge it by.
const SHOWN: usize = 4000;
const SHOWN_BEFORE: usize = 1200;
/// The most characters of a reply that goes on with earlier work at its level, unjudged ("yes", "go on").
const GOES_ON: usize = 20;
/// The conversations whose level is kept: the main agent's and its background agents'.
const AGENTS_KEPT: usize = 16;

const JUDGE: &str = "You sort the requests people make to a coding agent by how strong a model the work needs. \
You do not do the work and do not answer the request. Reply with one word, the level:\n\
small - a greeting or a thank-you, a question answered from a file or two, one command, a commit, a rename or \
another mechanical edit whose place is known.\n\
usual - everyday work: a fix with a failing test or a clear error, a feature within a few files, tests, \
explaining how a part of a project works.\n\
hard - a review of someone's change, a bug whose cause is unclear, a change across many modules, design, \
concurrency, security, performance.\n\
hardest - rare: long work on its own with many parts that depend on each other, or a problem others failed at.\n\
A short reply that goes on with earlier work (\"yes\", \"go on\", \"fix it\") has the level of that work. \
Between two levels, take the higher.";

/// Added to [`JUDGE`] for the agent the person talks to, which hands work to background agents: each of those is
/// judged on its own task, so the work in the request is not what this one's model is for.
const JUDGE_OF_THE_ONE_THAT_HANDS_OVER: &str = "The agent you sort for hands work to background agents, and each \
of them is sorted on its own task. Sort by what this agent does itself: splitting the work, starting agents, \
reading their reports, checking and answering. Work it would hand over (an implementation, a review, a search \
through many files) makes its level usual at most, however large the work is; work it does itself is sorted as \
above.";

/// What the turns of one `…:auto` share: its models, those that refused lately, and the one that failed at the work.
struct Ladder {
    /// The models by strength, pool by pool, and last the agent's own default.
    models: Vec<CliModel>,
    /// The pool of each of them (the default's is past the last).
    pool: Vec<usize>,
    /// The pool each of [`LEVELS`] is worked by.
    levels: [usize; 4],
    refused: Mutex<Vec<Option<Instant>>>,
    failed: Mutex<Option<Failure>>,
    /// The level each of the last conversations was judged to have, by its first message, the latest last.
    judged: Mutex<Vec<(String, usize)>>,
}

/// A model failed at the work, and it is not done yet.
struct Failure {
    /// The conversation it is of, by its first message: the agent outlives its conversations.
    conversation: String,
    /// The level the work was judged to have.
    work: usize,
    /// The model, by its place in [`Ladder::models`].
    model: usize,
    why: String,
}

impl Ladder {
    /// The place of the first model of the pool whose own level this is.
    fn own(&self, level: usize) -> usize {
        self.pool.iter().position(|pool| *pool == self.levels[level]).unwrap_or(0)
    }

    /// The level to work at on a request judged `work`: that one, or where a model failed at this work, the first
    /// with a stronger model (the last, when there is none); and what the person is told when one takes over.
    fn raised(&self, work: usize, conversation: &str) -> (usize, Option<String>) {
        let failed = self.failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // (A smaller request is other work: a question on the side, a commit.)
        let Some(failure) = failed.as_ref().filter(|f| f.conversation == conversation && work >= f.work) else {
            return (work, None);
        };
        let failed = self.pool[failure.model];
        let level = (work..LEVELS.len()).find(|level| self.levels[*level] > failed).unwrap_or(LEVELS.len() - 1);
        let next = self.order(level)[0];
        // (No stronger one, or it refused lately: nothing takes over.)
        let over = level > work && self.pool[next] > failed && next < self.models.len() - 1;
        let note = over.then(|| {
            let (next, before) = (self.models[next].name(), self.models[failure.model].name());
            format!("{next} takes over from {before}: {}.", failure.why)
        });
        (level, note)
    }

    /// The models to try for `level`, in order: its pool's, the stronger ones, the weaker ones, the agent's default;
    /// those that refused lately are left out, unless that leaves none.
    fn order(&self, level: usize) -> Vec<usize> {
        let default = self.models.len() - 1;
        let own = self.own(level);
        let all: Vec<usize> = (own..default).chain((0..own).rev()).chain([default]).collect();
        let refused = self.refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let rested: Vec<usize> =
            all.iter().copied().filter(|i| refused[*i].is_none_or(|at| at.elapsed() >= REST)).collect();
        if rested.is_empty() { all } else { rested }
    }
}

pub struct Auto {
    name: String,
    ladder: Arc<Ladder>,
    /// It is the agent that hands work to background agents.
    hands_over: bool,
}

impl Auto {
    /// The chooser `name` names: `claude`, `codex` or `cursor`, alone or with `:auto`; none for any other name.
    pub fn new(name: &str) -> Option<Auto> {
        let (cli, model) = cli::parse(name)?;
        if model.is_some_and(|m| m != "auto") {
            return None;
        }
        let pools = match cli {
            Cli::Claude => &CLAUDE,
            Cli::Codex => &CODEX,
            Cli::Cursor => &CURSOR,
        };
        Some(Auto::of(name, pools, CliModel::new))
    }

    /// The chooser of `pools`, each model opened by `open`.
    fn of(name: &str, pools: &Pools, open: impl Fn(&str) -> Option<CliModel>) -> Auto {
        let (mut models, mut pool) = (Vec::new(), Vec::new());
        let named = pools.models.iter().enumerate().flat_map(|(at, names)| names.iter().map(move |name| (at, *name)));
        for (at, name) in named.chain([(pools.models.len(), pools.default)]) {
            if let Some(model) = open(name) {
                models.push(model);
                pool.push(at);
            }
        }
        let refused = Mutex::new(vec![None; models.len()]);
        let ladder =
            Ladder { models, pool, levels: pools.levels, refused, failed: Mutex::new(None), judged: Mutex::default() };
        Auto { name: name.trim().to_string(), ladder: Arc::new(ladder), hands_over: false }
    }

    /// The chooser for the agent that hands work to background agents.
    pub fn handing_over(mut self) -> Auto {
        self.hands_over = true;
        self
    }

    /// The level of the conversation's last request, and what asking cost.
    fn judge(&self, messages: &[Value], interrupt: &Interrupt) -> (usize, Option<Usage>) {
        let system =
            if self.hands_over { format!("{JUDGE}\n{JUDGE_OF_THE_ONE_THAT_HANDS_OVER}") } else { JUDGE.into() };
        let asked = [json!({"role": "system", "content": system}), json!({"role": "user", "content": shown(messages)})];
        let none = json!([]);
        let request = Request {
            messages: &asked,
            tools: &none,
            effort: Effort::Low,
            max_tokens: 50,
            session_prefix: None,
            prompt_tokens: crate::budget::Budget::default().prompt_tokens(),
            require_tool: false,
            schema: None,
            left_usd: None,
        };
        // (The first of the weakest pool that has not refused lately; one that refuses now is left to rest, and
        // the next request is judged by another.)
        let judge = self.ladder.order(0)[0];
        match self.ladder.models[judge].complete(&request, interrupt, &mut |_| {}) {
            Ok(reply) => (level_in(&reply.content).unwrap_or(USUAL), reply.usage),
            Err(ModelError::Server(_)) if !interrupt.is_raised() => {
                self.ladder.refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[judge] =
                    Some(Instant::now());
                (USUAL, None)
            }
            Err(_) => (USUAL, None),
        }
    }
}

impl Model for Auto {
    fn name(&self) -> &str {
        &self.name
    }

    /// (Its models are one agent's.)
    fn tells_cost(&self) -> Option<bool> {
        self.ladder.models.first().and_then(Model::tells_cost)
    }

    fn for_turn(&self, messages: &[Value], interrupt: &Interrupt) -> Option<ForTurn> {
        // (With no reply in it yet, the conversation is a new one, though it may begin as an earlier one did.)
        let going = messages.iter().any(|m| m["role"] == "assistant");
        if !going {
            *self.ladder.failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        let first = messages.iter().find(|m| m["role"] == "user").and_then(|m| m["content"].as_str());
        let conversation = first.unwrap_or_default().to_string();
        // (A short reply that goes on with the work, "yes", "go on", has that work's level: the judge is not asked.)
        let last = messages.iter().rev().find(|m| m["role"] == "user").and_then(|m| m["content"].as_str());
        let short = last.is_some_and(|said| !said.trim().contains('\n') && said.trim().chars().count() <= GOES_ON);
        let mut judged = self.ladder.judged.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = judged.iter().rev().find(|(c, _)| *c == conversation).map(|(_, work)| *work);
        drop(judged);
        let (work, usage) = match before.filter(|_| going && short) {
            Some(work) => (work, None),
            None => self.judge(messages, interrupt),
        };
        judged = self.ladder.judged.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        judged.retain(|(c, _)| *c != conversation);
        judged.push((conversation.clone(), work));
        if judged.len() > AGENTS_KEPT {
            judged.remove(0);
        }
        drop(judged);
        let (level, note) = self.ladder.raised(work, &conversation);
        let at = AtomicUsize::new(self.ladder.order(level)[0]);
        let model = Arc::new(Chosen { ladder: Arc::clone(&self.ladder), conversation, work, level, at });
        Some(ForTurn { model, usage, note })
    }

    /// (A call outside a turn: a turn of its own.)
    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        match self.for_turn(request.messages, interrupt) {
            Some(turn) => turn.model.complete(request, interrupt, on),
            None => self.ladder.models[self.ladder.order(USUAL)[0]].complete(request, interrupt, on),
        }
    }
}

/// The model of one turn.
struct Chosen {
    ladder: Arc<Ladder>,
    conversation: String,
    /// The level the request was judged to have, and the one it is worked at ([`Ladder::raised`]).
    work: usize,
    level: usize,
    /// The one at work.
    at: AtomicUsize,
}

impl Model for Chosen {
    fn name(&self) -> &str {
        self.ladder.models[self.at.load(Ordering::Relaxed)].name()
    }

    fn turn_effort(&self) -> Option<Effort> {
        Some(EFFORTS[self.level])
    }

    fn worked(&self, failure: Option<&str>) {
        let mut failed = self.ladder.failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = failed.as_ref().filter(|f| f.conversation == self.conversation).map(|f| f.work);
        // (How a smaller request went says nothing of the work a model failed at.)
        if before.is_some_and(|work| work > self.work) {
            return;
        }
        *failed = failure.map(|why| Failure {
            conversation: self.conversation.clone(),
            // (The same work, though it may be judged harder once a model failed at it.)
            work: before.unwrap_or(self.work),
            model: self.at.load(Ordering::Relaxed),
            why: why.to_string(),
        });
    }

    fn complete(
        &self,
        request: &Request<'_>,
        interrupt: &Interrupt,
        on: &mut dyn FnMut(&Delta),
    ) -> Result<Reply, ModelError> {
        let now = self.at.load(Ordering::Relaxed);
        let others = self.ladder.order(self.level).into_iter().filter(|i| *i != now);
        let mut refused: Vec<(usize, String)> = Vec::new();
        let mut first = None;
        for i in std::iter::once(now).chain(others) {
            let mut began = false;
            let reply = self.ladder.models[i].complete(request, interrupt, &mut |delta| {
                began = true;
                on(delta);
            });
            match reply {
                // (Refused before a word: another model may do it. The same words from two models are the
                // account's refusal, not a model's: signed out, or the whole plan used up.)
                Err(ModelError::Server(why)) if !began && !interrupt.is_raised() => {
                    let same = refused.last().is_some_and(|(_, before)| *before == why);
                    first.get_or_insert_with(|| ModelError::Server(why.clone()));
                    if same {
                        break;
                    }
                    refused.push((i, why));
                }
                Err(e) => return Err(first.unwrap_or(e)),
                Ok(reply) => {
                    self.at.store(i, Ordering::Relaxed);
                    if !refused.is_empty() {
                        let mut rest = self.ladder.refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        for (model, _) in refused {
                            rest[model] = Some(Instant::now());
                        }
                    }
                    return Ok(reply);
                }
            }
        }
        Err(first.unwrap_or_else(|| ModelError::Server("no model answered".into())))
    }
}

/// The level a reply names.
fn level_in(reply: &str) -> Option<usize> {
    let reply = reply.to_lowercase();
    reply.split(|c: char| !c.is_alphabetic()).find_map(|word| LEVELS.iter().position(|level| *level == word))
}

/// What a request is judged by: its words, and what was said just before it.
fn shown(messages: &[Value]) -> String {
    let said = |role: &str, before: usize| {
        let at = messages[..before]
            .iter()
            .rposition(|m| m["role"] == role && m["content"].as_str().is_some_and(|text| !text.trim().is_empty()))?;
        Some((at, messages[at]["content"].as_str().unwrap_or_default()))
    };
    let (at, request) = said("user", messages.len()).unwrap_or((0, ""));
    let mut out = String::new();
    if let Some((_, earlier)) = said("user", at) {
        out.push_str(&format!("<earlier_request>\n{}\n</earlier_request>\n", ends(earlier, SHOWN_BEFORE)));
    }
    if let Some((_, answer)) = said("assistant", at) {
        out.push_str(&format!("<agents_answer>\n{}\n</agents_answer>\n", ends(answer, SHOWN_BEFORE)));
    }
    out + &format!("<request>\n{}\n</request>\nThe level of <request>, in one word:", ends(request, SHOWN))
}

/// `text`, or its start and its end when it is longer than `most` characters.
fn ends(text: &str, most: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= most {
        return text.to_string();
    }
    let (start, end) = (&chars[..most / 2], &chars[chars.len() - most / 2..]);
    format!("{}\n[…]\n{}", start.iter().collect::<String>(), end.iter().collect::<String>())
}

#[cfg(all(test, unix))]
mod tests;
