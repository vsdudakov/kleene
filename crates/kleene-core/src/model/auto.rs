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
mod tests {
    use super::*;

    /// `claude:auto` with a program in Claude Code's place: the weakest model says `level`, those in `refusing`
    /// refuse, any other answers with its own name. Each call leaves a line in `calls`.
    fn auto(dir: &std::path::Path, level: &str, refusing: &str) -> Auto {
        let program = dir.join("agent");
        let script = format!(
            r#"#!/bin/sh
model=default; system=
while [ $# -gt 0 ]; do
  case "$1" in --model) model=$2; shift;; --system-prompt) system=$2; shift;; esac
  shift
done
cat > /dev/null
case "$system" in "You sort"*) echo judge >> '{0}/calls'; say='{level}';; *) echo "$model" >> '{0}/calls'; say=$model
  case " {refusing} " in *" $model "*)
    echo "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"no $model left\"}}"; exit 1;; esac;;
esac
echo "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$say\"}}"
"#,
            dir.display()
        );
        crate::process::write_script(&program, &script);
        Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)))
    }

    /// `cursor:auto` with a program in Cursor's agent's place, as [`auto`]: those in `refusing` are not in the plan.
    fn cursor(dir: &std::path::Path, level: &str, refusing: &str) -> Auto {
        let program = dir.join("cursor-agent");
        let script = format!(
            r#"#!/bin/sh
model=auto
while [ $# -gt 0 ]; do
  case "$1" in --model) model=$2; shift;; esac
  shift
done
case "$(cat)" in *"You sort"*) who=judge; say='{level}';; *) who=$model; say=$model;; esac
echo "$who $model" >> '{0}/calls'
case " {refusing} " in *" $model "*) echo "Cannot use this model: $model." >&2; exit 1;; esac
echo "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"$say\"}}]}}}}"
echo '{{"type":"result","subtype":"success","is_error":false,"result":""}}'
"#,
            dir.display()
        );
        crate::process::write_script(&program, &script);
        Auto::of("cursor", &CURSOR, |name| CliModel::new(name).map(|m| m.with_program(&program)))
    }

    #[test]
    fn cursor_s_pools_have_a_model_of_each_provider_and_one_not_in_the_plan_gives_way_to_the_next_of_its_pool() {
        let tmp = tempfile::tempdir().unwrap();
        let auto = cursor(tmp.path(), "usual", "claude-haiku-5-5-low claude-sonnet-5-5-medium");
        let (name, reply) = turn(&auto);
        let medium = "gpt-6.2-sol-medium";
        assert_eq!((name, reply.unwrap().content), (format!("cursor:{medium}"), medium.to_string()));
        // (The judge that refused rests too: the next request is judged by the next of the light pool.)
        assert_eq!(turn(&auto).0, format!("cursor:{medium}"));
        let calls = std::fs::read_to_string(tmp.path().join("calls")).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                "judge claude-haiku-5-5-low",
                "claude-sonnet-5-5-medium claude-sonnet-5-5-medium",
                "gpt-6.2-sol-medium gpt-6.2-sol-medium",
                "judge gpt-6.2-sol-low",
                "gpt-6.2-sol-medium gpt-6.2-sol-medium",
            ]
        );
    }

    #[test]
    fn cursor_s_levels_go_to_its_light_medium_and_heavy_pools() {
        let ladder = Auto::new("cursor").unwrap().ladder;
        let at = |level| ladder.models[ladder.order(level)[0]].name().to_string();
        assert_eq!(at(0), "cursor:claude-haiku-5-5-low");
        assert_eq!(at(1), "cursor:claude-sonnet-5-5-medium");
        assert_eq!([at(2), at(3)], ["cursor:claude-opus-5-5-high", "cursor:claude-opus-5-5-high"]);
        assert_eq!(ladder.models.last().unwrap().name(), "cursor:default", "Cursor's own Auto, the last");
        // (A model of the heavy pool that failed at the work: none stronger takes over.)
        let failure = Failure { conversation: "fix it".into(), work: 2, model: 6, why: "it failed".into() };
        *ladder.failed.lock().unwrap() = Some(failure);
        assert_eq!(ladder.raised(2, "fix it"), (3, None));
    }

    fn turn(auto: &Auto) -> (String, Result<Reply, ModelError>) {
        let messages = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "go"})];
        let none = json!([]);
        let request = Request {
            messages: &messages,
            tools: &none,
            effort: Effort::Low,
            max_tokens: 100,
            session_prefix: None,
            prompt_tokens: crate::budget::Budget::default().prompt_tokens(),
            require_tool: false,
            schema: None,
            left_usd: None,
        };
        let model = auto.for_turn(&messages, &Interrupt::default()).unwrap().model;
        let reply = model.complete(&request, &Interrupt::default(), &mut |_| {});
        (model.name().to_string(), reply)
    }

    #[test]
    fn the_agent_s_bare_name_and_auto_choose_and_any_other_name_is_that_model() {
        for name in ["claude", "claude:auto", "codex", "codex:auto", "cursor", "cursor:auto"] {
            assert_eq!(Auto::new(name).unwrap().name(), name);
        }
        for name in ["claude:default", "claude:opus", "codex:gpt-6-luna", "cursor:default", "inkling-2-mini"] {
            assert!(Auto::new(name).is_none(), "{name}");
        }
    }

    #[test]
    fn the_turn_is_the_work_of_the_model_for_the_request_s_level() {
        for (said, model, effort) in [
            ("small", "haiku", Effort::Low),
            ("Usual.", "sonnet", Effort::Medium),
            ("hard", "opus", Effort::Medium),
            ("hardest", "fable", Effort::High),
            ("I cannot say", "sonnet", Effort::Medium),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let auto = auto(tmp.path(), said, "");
            let chosen = auto.for_turn(&[], &Interrupt::default()).unwrap().model;
            assert_eq!(chosen.turn_effort(), Some(effort), "{said}");
            let (name, reply) = turn(&auto);
            assert_eq!((name, reply.unwrap().content), (format!("claude:{model}"), model.to_string()), "{said}");
        }
    }

    #[test]
    fn the_agent_that_hands_work_over_is_judged_by_what_it_does_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let program = tmp.path().join("agent");
        // (The judge says `hardest` of any request, unless it was told the agent hands the work over.)
        let script = r#"#!/bin/sh
system=
while [ $# -gt 0 ]; do
  case "$1" in --system-prompt) system=$2; shift;; esac
  shift
done
cat > /dev/null
case "$system" in *"hands work to background agents"*) say=usual;; *) say=hardest;; esac
echo "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$say\"}"
"#;
        crate::process::write_script(&program, script);
        let open = || Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)));
        let messages = [json!({"role": "user", "content": "big work"})];
        let chosen = |auto: &Auto| {
            let model = auto.for_turn(&messages, &Interrupt::default()).unwrap().model;
            (model.name().to_string(), model.turn_effort())
        };
        assert_eq!(chosen(&open()), ("claude:fable".to_string(), Some(Effort::High)));
        assert_eq!(chosen(&open().handing_over()), ("claude:sonnet".to_string(), Some(Effort::Medium)));
    }

    #[test]
    fn a_short_reply_that_goes_on_keeps_the_level_of_the_work_and_the_judge_is_not_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let (program, calls) = (tmp.path().join("agent"), tmp.path().join("calls"));
        let script = format!(
            "#!/bin/sh\ncat > /dev/null\necho x >> '{}'\necho '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"hard\"}}'\n",
            calls.display()
        );
        crate::process::write_script(&program, &script);
        let auto = Auto::of("claude", &CLAUDE, |name| CliModel::new(name).map(|m| m.with_program(&program)));
        let asked = || std::fs::read_to_string(&calls).map_or(0, |t| t.lines().count());
        let level = |messages: &[Value]| {
            let model = auto.for_turn(messages, &Interrupt::default()).unwrap().model;
            model.name().to_string()
        };
        let mut messages = vec![json!({"role": "user", "content": "find why the login fails"})];
        let hard = level(&messages);
        assert_eq!(asked(), 1);
        let usual = auto.ladder.models[auto.ladder.own(USUAL)].name().to_string();
        assert_ne!(hard, usual, "the judge's level, not the usual one");
        messages.push(json!({"role": "assistant", "content": "The token expires early. Fix it?"}));
        messages.push(json!({"role": "user", "content": "да, делай"}));
        assert_eq!((level(&messages), asked()), (hard, 1), "a short reply is not judged");
        messages.push(json!({"role": "assistant", "content": "Fixed."}));
        messages.push(json!({"role": "user", "content": "now add a test for the expiry, and one for the refresh"}));
        let _ = level(&messages);
        assert_eq!(asked(), 2, "a request of its own is judged");
        let other = [json!({"role": "user", "content": "да"})];
        let _ = level(&other);
        assert_eq!(asked(), 3, "a new conversation is judged, however short");
    }

    #[test]
    fn codex_s_two_models_share_the_four_levels() {
        let ladder = Auto::new("codex").unwrap().ladder;
        let at = |level| ladder.models[ladder.order(level)[0]].name().to_string();
        assert_eq!([at(0), at(1)], ["codex:gpt-6.2-sol", "codex:gpt-6.2-sol"]);
        assert_eq!([at(2), at(3)], ["codex:gpt-6.3-astra", "codex:gpt-6.3-astra"]);
    }

    #[test]
    fn a_model_that_refuses_is_passed_over_and_not_asked_again_for_a_while() {
        let tmp = tempfile::tempdir().unwrap();
        let auto = auto(tmp.path(), "hardest", "fable");
        assert_eq!(turn(&auto).1.unwrap().content, "opus");
        assert_eq!(turn(&auto).0, "claude:opus");
        let calls = std::fs::read_to_string(tmp.path().join("calls")).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), ["judge", "fable", "opus", "judge", "opus"]);
    }

    /// A turn of `auto`'s in the conversation that began with `first`, which ended so; its model, its effort and
    /// what the person was told.
    fn works(auto: &Auto, first: &str, failure: Option<&str>) -> (String, Option<Effort>, Option<String>) {
        let messages = [
            json!({"role": "user", "content": first}),
            json!({"role": "assistant", "content": "Tried."}),
            json!({"role": "user", "content": "go on"}),
        ];
        let turn = auto.for_turn(&messages, &Interrupt::default()).unwrap();
        turn.model.worked(failure);
        (turn.model.name().to_string(), turn.model.turn_effort(), turn.note)
    }

    #[test]
    fn a_model_that_fails_at_the_work_gives_way_to_a_stronger_one_until_the_work_is_done() {
        let tmp = tempfile::tempdir().unwrap();
        let auto = auto(tmp.path(), "usual", "");
        let why = "`cargo test` failed 3 times, each after an edit";
        let failed = Some(why);
        let told = |next: &str, before: &str| Some(format!("claude:{next} takes over from claude:{before}: {why}."));
        let medium = Some(Effort::Medium);
        assert_eq!(works(&auto, "fix it", failed), ("claude:sonnet".into(), medium, None));
        assert_eq!(works(&auto, "another", None).0, "claude:sonnet", "another conversation");
        assert_eq!(works(&auto, "fix it", failed).0, "claude:sonnet", "which took the place of this one");
        assert_eq!(works(&auto, "fix it", failed), ("claude:opus".into(), medium, told("opus", "sonnet")));
        assert_eq!(works(&auto, "fix it", failed), ("claude:fable".into(), Some(Effort::High), told("fable", "opus")));
        // (There is none stronger: it goes on, and nothing takes over.)
        assert_eq!(works(&auto, "fix it", None), ("claude:fable".into(), Some(Effort::High), None));
        assert_eq!(works(&auto, "fix it", None), ("claude:sonnet".into(), medium, None), "done: the usual choice");
    }

    #[test]
    fn a_smaller_request_and_a_new_conversation_keep_their_own_model() {
        let tmp = tempfile::tempdir().unwrap();
        let usual = auto(tmp.path(), "usual", "");
        works(&usual, "fix it", Some("it failed"));
        let small = Auto { name: "claude".into(), ladder: Arc::clone(&usual.ladder), hands_over: false };
        std::fs::create_dir(tmp.path().join("small")).unwrap();
        let judge = auto(&tmp.path().join("small"), "small", "");
        let (level, _) = judge.judge(&[], &Interrupt::default());
        assert_eq!(small.ladder.raised(level, "fix it"), (0, None), "a commit on the side");
        assert_eq!(usual.ladder.raised(1, "fix it").0, 2);
        // (The same first words, with no reply to them yet.)
        let first = [json!({"role": "user", "content": "fix it"})];
        assert_eq!(usual.for_turn(&first, &Interrupt::default()).unwrap().model.name(), "claude:sonnet");
    }

    #[test]
    fn nothing_takes_over_when_the_stronger_models_refused_lately() {
        let tmp = tempfile::tempdir().unwrap();
        let auto = auto(tmp.path(), "usual", "");
        works(&auto, "fix it", Some("it failed"));
        for model in [2, 3] {
            auto.ladder.refused.lock().unwrap()[model] = Some(Instant::now());
        }
        let (model, _, note) = works(&auto, "fix it", None);
        assert_eq!((model.as_str(), note), ("claude:sonnet", None));
    }

    #[test]
    fn codex_s_stronger_model_takes_over_too() {
        let ladder = Auto::new("codex").unwrap().ladder;
        let failure = Failure { conversation: "fix it".into(), work: 0, model: 0, why: "it failed".into() };
        *ladder.failed.lock().unwrap() = Some(failure);
        let (level, note) = ladder.raised(0, "fix it");
        assert_eq!(
            (level, note.as_deref()),
            (2, Some("codex:gpt-6.3-astra takes over from codex:gpt-6.2-sol: it failed."))
        );
    }

    #[test]
    fn when_every_model_refuses_the_first_refusal_is_said() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, reply) = turn(&auto(tmp.path(), "usual", "haiku sonnet opus fable default"));
        assert!(reply.unwrap_err().to_string().contains("no sonnet left"));
    }

    #[test]
    fn a_request_is_judged_with_what_was_said_before_it() {
        let messages = [
            json!({"role": "system", "content": "S"}),
            json!({"role": "user", "content": "why does it deadlock?"}),
            json!({"role": "assistant", "content": "Two locks. Fix it?"}),
            json!({"role": "user", "content": "да"}),
        ];
        let text = shown(&messages);
        assert!(text.contains("<earlier_request>\nwhy does it deadlock?") && text.contains("Two locks. Fix it?"));
        assert!(text.contains("<request>\nда\n</request>"));
        assert!(!shown(&messages[..2]).contains("earlier_request"));
        assert!(ends(&"я".repeat(9000), SHOWN).chars().count() < SHOWN + 10);
    }
}
