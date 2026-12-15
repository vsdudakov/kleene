//! `claude:auto` and `codex:auto`: the agent's model chosen by the request, one for a whole turn.
//!
//! A quick model is asked one short question before the turn: how hard is this request? The turn is then the
//! work of the model for that level. One model a turn, never one a step: Claude Code and Codex work through a
//! turn in one process ([`super::cli`]), and another model would have to read the conversation anew.
//!
//! A model that refuses the call (the plan has none of it left, or never had it) is passed over for the next one,
//! and left alone for a while.

use super::cli::{self, Cli, CliModel};
use super::{Delta, Effort, ForTurn, Model, ModelError, Reply, Request, Usage};
use crate::interrupt::Interrupt;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The models shared out among [`LEVELS`], the weakest first; the weakest also judges the requests.
const CLAUDE: [&str; 4] = ["claude:haiku", "claude:sonnet", "claude:opus", "claude:fable"];
/// (The names are of Codex's catalog, `codex debug models`. Luna, the cheapest, is left out: asked where something is
/// in the project it says "I'll look" and ends its turn there, one time in four at `low`, and at `medium` too.)
const CODEX: [&str; 2] = ["codex:gpt-6.2-sol", "codex:gpt-6.3-astra"];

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

/// What the turns of one `…:auto` share: its models, and those that refused lately.
struct Ladder {
    /// The models by strength, and last the agent's own default, for when none of the names is served any more.
    models: Vec<CliModel>,
    refused: Mutex<Vec<Option<Instant>>>,
}

impl Ladder {
    /// The models to try for `level`, in order: its own, the stronger ones, the weaker ones, the agent's default;
    /// those that refused lately are left out, unless that leaves none.
    fn order(&self, level: usize) -> Vec<usize> {
        let default = self.models.len() - 1;
        let own = level * default / LEVELS.len();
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
}

impl Auto {
    /// The chooser `name` names: `claude` or `codex`, alone or with `:auto`; none for any other name.
    pub fn new(name: &str) -> Option<Auto> {
        let (cli, model) = cli::parse(name)?;
        if model.is_some_and(|m| m != "auto") {
            return None;
        }
        let (names, default): (&[&str], _) = match cli {
            Cli::Claude => (&CLAUDE, "claude:default"),
            Cli::Codex => (&CODEX, "codex:default"),
        };
        Some(Auto::of(name, names.iter().copied().chain([default]).filter_map(CliModel::new).collect()))
    }

    fn of(name: &str, models: Vec<CliModel>) -> Auto {
        let refused = Mutex::new(vec![None; models.len()]);
        Auto { name: name.trim().to_string(), ladder: Arc::new(Ladder { models, refused }) }
    }

    /// The level of the conversation's last request, and what asking cost.
    fn judge(&self, messages: &[Value], interrupt: &Interrupt) -> (usize, Option<Usage>) {
        let asked = [json!({"role": "system", "content": JUDGE}), json!({"role": "user", "content": shown(messages)})];
        let none = json!([]);
        let request = Request {
            messages: &asked,
            tools: &none,
            effort: Effort::Low,
            max_tokens: 50,
            require_tool: false,
            schema: None,
        };
        match self.ladder.models[0].complete(&request, interrupt, &mut |_| {}) {
            Ok(reply) => (level_in(&reply.content).unwrap_or(USUAL), reply.usage),
            Err(_) => (USUAL, None),
        }
    }
}

impl Model for Auto {
    fn name(&self) -> &str {
        &self.name
    }

    fn for_turn(&self, messages: &[Value], interrupt: &Interrupt) -> Option<ForTurn> {
        let (level, usage) = self.judge(messages, interrupt);
        let at = AtomicUsize::new(self.ladder.order(level)[0]);
        Some(ForTurn { model: Arc::new(Chosen { ladder: Arc::clone(&self.ladder), level, at }), usage })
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
    use std::os::unix::fs::PermissionsExt;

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
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let names = CLAUDE.into_iter().chain(["claude:default"]);
        Auto::of("claude", names.map(|n| CliModel::new(n).unwrap().with_program(&program)).collect())
    }

    fn turn(auto: &Auto) -> (String, Result<Reply, ModelError>) {
        let messages = [json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "go"})];
        let none = json!([]);
        let request = Request {
            messages: &messages,
            tools: &none,
            effort: Effort::Low,
            max_tokens: 100,
            require_tool: false,
            schema: None,
        };
        let model = auto.for_turn(&messages, &Interrupt::default()).unwrap().model;
        let reply = model.complete(&request, &Interrupt::default(), &mut |_| {});
        (model.name().to_string(), reply)
    }

    #[test]
    fn the_agent_s_bare_name_and_auto_choose_and_any_other_name_is_that_model() {
        for name in ["claude", "claude:auto", "codex", "codex:auto"] {
            assert_eq!(Auto::new(name).unwrap().name(), name);
        }
        for name in ["claude:default", "claude:opus", "codex:gpt-6-luna", "inkling-2-mini"] {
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
