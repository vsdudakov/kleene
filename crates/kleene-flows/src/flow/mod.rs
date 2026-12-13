//! Flows: what a run does, as states and rules. A state has one step — the
//! harness's code, a model call, a question to the person, or a hand-off —
//! and the first rule from it whose `when` holds picks the next state.
//! Flows are TOML, compiled and checked like a program before anything runs.

pub mod expr;
pub mod facts;
mod library;
pub mod pipeline;

pub use library::{Entry, Library, install};

/// The fix task that asks for nothing but a passing check; any other task
/// sets `task.asked`, so a fix whose check already passes still does it.
pub const CHECK_ONLY_TASK: &str = "Make the check pass.";

use crate::model::Effort;
use expr::Expr;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// The harness steps: code, no model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    /// Adds the latest user message without fetching repository context.
    Message,
    /// Runs the check; sets `check.*`.
    Check,
    /// Puts the failing output and the source it points at in front of the model.
    Gather,
    /// Puts the person's message and what it names in front of the model.
    Context,
    /// Restores the files as they were before the last model edit.
    Rollback,
    /// Says what changed, from the files themselves.
    Summarize,
    /// Puts the changes to review (uncommitted, else the branch) in front of the model.
    GatherDiff,
    /// Puts the code a review request names (the files the model found)
    /// in front of the model as a whole-file change; sets `diff.empty`
    /// when it names none.
    GatherScope,
    /// Adds the definitions and callers of what the changes touch.
    GatherContext,
    CollectReviewContext,
    /// Splits the task into independent units run by child agents, when it pays.
    Split,
    /// Puts the units' results together.
    Merge,
    /// Tells the model where to make its change now: the files the task
    /// names, else the source files it has read.
    Target,
    /// Reviews a large change a file at a time, a few files at once, and
    /// leaves the candidates as one draft for the audit.
    ReviewFiles,
    /// Runs the check against one small mistake in each function the task
    /// names; sets `mutants.ran`, and `mutant.survived` when the check
    /// still passes on one (the tests miss it).
    Mutants,
    /// Shows the working tree's state after an operation (`git status`, the
    /// last commit, how far from its upstream); sets `state.shown`.
    GitState,
    /// Checks that a review's findings cite code it was shown, and tells
    /// the model which do not; sets `review.reported` once the report passes.
    Audit,
    /// Posts the finished review as a comment on the pull request the request names (`gh pr comment`),
    /// through the permission gate: the one step of a review that writes outside this computer.
    PublishReview,
    /// Looks in the lines the run added for what must not be committed (a
    /// key, a debugger's stop, a merge mark, a line crediting an AI); sets
    /// `hygiene.clean` or `hygiene.fails`.
    Hygiene,
    /// Forgets the brief of an earlier piece of an artist's work.
    AssetBegin,
    /// Sets `brief.kept` when the model has recorded what its work is accepted on.
    AssetBrief,
    /// Measures the files the brief names (a model with Blender, a picture
    /// by its pixels) and shows them; sets `asset.passes` or `asset.fails`,
    /// and `asset.references` when there are pictures to compare with.
    AssetCheck,
}

impl Harness {
    const ALL: [(&'static str, Harness); 22] = [
        ("check", Harness::Check),
        ("gather", Harness::Gather),
        ("context", Harness::Context),
        ("message", Harness::Message),
        ("rollback", Harness::Rollback),
        ("summarize", Harness::Summarize),
        ("gather_diff", Harness::GatherDiff),
        ("gather_scope", Harness::GatherScope),
        ("gather_context", Harness::GatherContext),
        ("collect_review_context", Harness::CollectReviewContext),
        ("split", Harness::Split),
        ("merge", Harness::Merge),
        ("target", Harness::Target),
        ("review_files", Harness::ReviewFiles),
        ("mutants", Harness::Mutants),
        ("git_state", Harness::GitState),
        ("audit_review", Harness::Audit),
        ("publish_review", Harness::PublishReview),
        ("hygiene", Harness::Hygiene),
        ("asset_begin", Harness::AssetBegin),
        ("asset_brief", Harness::AssetBrief),
        ("asset_check", Harness::AssetCheck),
    ];

    fn named(name: &str) -> Option<Harness> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, h)| *h)
    }
}

/// Execution role is part of the typed flow, independent of prompt filenames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    #[default]
    Act,
    Reproduce,
    Review,
    Docs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelStep {
    pub contract: Option<StageContract>,
    pub role: ModelRole,
    pub tools: Vec<String>,
    /// A prompt fragment told once, the first time the state is entered.
    pub prompt: Option<String>,
    pub effort: Option<Effort>,
    pub max_tokens: Option<u32>,
    /// Variants to sample. Read and checked; v1 runs one (see ARCHITECTURE.md).
    pub samples: u32,
    /// The context budget of this state's requests, in tokens.
    pub budget: Option<usize>,
    /// Only reading: the gate refuses edits and any command that is not read-only.
    pub read_only: bool,
    /// After each edit, the edited file's fastest check; its errors join the result.
    pub diagnostics: bool,
    /// The JSON the state's answer in words must be: the endpoint is asked to
    /// decode to its schema, so the answer always parses.
    pub output: Option<Output>,
}

/// A model state's answer as data the harness reads. Decoding to the schema
/// fixes the answer's form only; whether its content is right is still checked
/// by the step that reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    /// Units of work: `[{goal, files, depends_on?}]` ([`crate::split::proposed`]).
    Plan,
    /// A review's files: a list of paths, or `{"changes_only": true}`.
    Scope,
    /// A change task's scope, acceptance and check ([`crate::artifacts::task::ChangePlan`]).
    ChangePlan,
}

impl Output {
    pub fn name(self) -> &'static str {
        match self {
            Output::Plan => "plan",
            Output::Scope => "scope",
            Output::ChangePlan => "change_plan",
        }
    }

    pub fn schema(self) -> serde_json::Value {
        use serde_json::json;
        let strings = json!({"type": "array", "items": {"type": "string"}});
        match self {
            Output::Plan => json!({"type": "array", "minItems": 1, "items": {
            "type": "object", "additionalProperties": false, "required": ["goal", "files"],
            "properties": {
                "goal": {"type": "string"},
                "files": strings,
                "depends_on": {"type": "array", "items": {"type": "integer", "minimum": 0}}
            }}}),
            Output::Scope => json!({"anyOf": [
                strings,
                {"type": "object", "additionalProperties": false, "required": ["changes_only"],
                 "properties": {"changes_only": {"const": true}}}
            ]}),
            Output::ChangePlan => json!({
            "type": "object", "additionalProperties": false,
            "required": ["files", "acceptance", "check", "approach", "reason"],
            "properties": {
                "files": {"type": "array", "minItems": 1, "items": {"type": "string"}},
                "acceptance": {"type": "array", "minItems": 1, "items": {"type": "string"}},
                "check": {"type": "string"},
                "approach": {"type": "string", "enum": ["repair", "change"]},
                "reason": {"type": "string"}
            }}),
        }
    }

    /// Whether the step that reads this answer can read `text` as it is.
    pub fn accepts(self, text: &str) -> bool {
        let text = text.trim();
        match self {
            Output::Plan => !crate::split::proposed(text).is_empty(),
            Output::Scope => {
                serde_json::from_str::<serde_json::Value>(text).ok() == Some(serde_json::json!({"changes_only": true}))
                    || matches!(
                        (text.find('['), text.rfind(']')),
                        (Some(start), Some(end)) if start < end
                            && crate::model::repair::json(&text[start..=end]).is_some_and(|v| v.is_array())
                    )
            }
            Output::ChangePlan => serde_json::from_str::<crate::artifacts::task::ChangePlan>(text).is_ok(),
        }
    }
}

/// The model's job at one state; the host still owns transitions and validation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageContract {
    pub inputs: String,
    pub action: String,
    pub outputs: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Harness(Harness),
    Model(ModelStep),
    /// Asks the person and waits for the answer.
    Person {
        ask: String,
    },
    /// Passes the task to a stronger model. v1 stops and tells the person.
    Handoff {
        to: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    State(String),
    Done,
    Stuck,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub from: String,
    pub when: Expr,
    pub to: Target,
    /// The effort of the next model call, over the state's own.
    pub effort: Option<Effort>,
    /// Told to the model before the next model call.
    pub note: Option<String>,
    /// The next model call must call a tool.
    pub require_tool: bool,
}

/// What the session puts in a flow's system prompt besides its fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextPart {
    Instructions,
    Memory,
    RepoMap,
}

#[derive(Clone, Debug)]
pub struct Flow {
    pub pipeline: Option<pipeline::Policy>,
    pub name: String,
    /// The fragment that opens the system prompt.
    pub system: String,
    pub context: Vec<ContextPart>,
    pub start: String,
    pub states: BTreeMap<String, Step>,
    pub rules: Vec<Rule>,
}

impl Flow {
    /// The first rule from `state` whose `when` holds.
    pub fn next(&self, state: &str, facts: &facts::Facts) -> Option<&Rule> {
        self.rules.iter().find(|r| r.from == state && r.when.holds(facts))
    }

    /// Every fragment it names.
    pub fn fragments(&self) -> Vec<&str> {
        let prompts = self.states.values().filter_map(|s| match s {
            Step::Model(m) => m.prompt.as_deref(),
            _ => None,
        });
        std::iter::once(self.system.as_str()).chain(prompts).collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FlowError {
    #[error("no flow `{0}`")]
    Missing(String),
    #[error("flow `{name}` is not valid TOML: {error}")]
    Syntax { name: String, error: String },
    #[error("flow `{name}`:\n  {}", problems.join("\n  "))]
    Invalid { name: String, problems: Vec<String> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFlow {
    pipeline: Option<pipeline::Policy>,
    name: String,
    /// When the flow is chosen, and what its work always is: read by [`Library::catalog`], not here.
    #[allow(dead_code)]
    description: Option<String>,
    #[allow(dead_code)]
    intent: Option<String>,
    system: String,
    #[serde(default)]
    context: Vec<String>,
    start: String,
    states: BTreeMap<String, RawState>,
    #[serde(default)]
    rules: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawState {
    step: String,
    contract: Option<StageContract>,
    #[serde(default)]
    role: ModelRole,
    #[serde(default)]
    tools: Vec<String>,
    prompt: Option<String>,
    effort: Option<String>,
    max_tokens: Option<u32>,
    samples: Option<u32>,
    budget: Option<usize>,
    ask: Option<String>,
    to: Option<String>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    diagnostics: bool,
    output: Option<Output>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    from: String,
    #[serde(default = "always")]
    when: String,
    to: String,
    effort: Option<String>,
    note: Option<String>,
    #[serde(default)]
    require_tool: bool,
}

fn always() -> String {
    "true".into()
}

/// What a flow may name: the registry's tools and the fragments that exist.
pub struct Known<'a> {
    pub tools: &'a [String],
    pub fragment: &'a dyn Fn(&str) -> bool,
}

/// Reads and checks a flow: every name resolves, every state is reachable
/// from the start, every state can reach an end.
pub fn compile(name: &str, text: &str, known: &Known<'_>) -> Result<Flow, FlowError> {
    let raw: RawFlow =
        toml::from_str(text).map_err(|e| FlowError::Syntax { name: name.into(), error: e.to_string() })?;
    let mut problems = Vec::new();
    let states = states_of(&raw, known, &mut problems);
    let rules = rules_of(&raw, &mut problems);
    let context = context_of(&raw.context, &mut problems);
    if !(known.fragment)(&raw.system) {
        problems.push(format!("system: no prompt fragment `{}`", raw.system));
    }
    if !states.contains_key(&raw.start) {
        problems.push(format!("start: no state `{}`", raw.start));
    } else if problems.is_empty() {
        problems.extend(shape_problems(&raw.start, &states, &rules));
    }
    if !problems.is_empty() {
        return Err(FlowError::Invalid { name: raw.name, problems });
    }
    let flow =
        Flow { pipeline: raw.pipeline, name: raw.name, system: raw.system, context, start: raw.start, states, rules };
    if let Some(policy) = &flow.pipeline {
        let problems = policy.validate(&flow);
        if !problems.is_empty() {
            return Err(FlowError::Invalid { name: flow.name.clone(), problems });
        }
    }
    Ok(flow)
}

fn states_of(raw: &RawFlow, known: &Known<'_>, problems: &mut Vec<String>) -> BTreeMap<String, Step> {
    let mut states = BTreeMap::new();
    for (name, s) in &raw.states {
        if name == "done" || name == "stuck" {
            problems.push(format!("state `{name}`: `done` and `stuck` are the ends, not states"));
            continue;
        }
        match step_of(s, known) {
            Ok(step) => {
                states.insert(name.clone(), step);
            }
            Err(why) => problems.push(format!("state `{name}`: {why}")),
        }
    }
    states
}

fn step_of(s: &RawState, known: &Known<'_>) -> Result<Step, String> {
    if let Some(contract) = &s.contract {
        if s.step != "model" {
            return Err("only model steps accept a model contract".into());
        }
        if [&contract.inputs, &contract.action, &contract.outputs].iter().any(|s| s.trim().is_empty()) {
            return Err("a model contract needs nonempty inputs, action and outputs".into());
        }
    }
    if s.role != ModelRole::Act && s.step != "model" {
        return Err("only a model step may declare a model role".into());
    }
    if let Some(h) = s.step.strip_prefix("harness:") {
        // A harness step is code: it reads neither, so naming one is a mistake.
        if s.prompt.is_some() {
            return Err("a harness step takes no `prompt`".into());
        }
        if s.output.is_some() {
            return Err("a harness step takes no `output`".into());
        }
        return Harness::named(h).map(Step::Harness).ok_or_else(|| {
            let names: Vec<_> = Harness::ALL.iter().map(|(n, _)| *n).collect();
            format!("no harness step `{h}` (there are {})", names.join(", "))
        });
    }
    // Only a model step is told a prompt: on any other it would be read by nothing.
    if s.prompt.is_some() && matches!(s.step.as_str(), "person" | "handoff") {
        return Err(format!("a {} step takes no `prompt`", s.step));
    }
    match s.step.as_str() {
        "model" => model_step(s, known).map(Step::Model),
        "person" => s.ask.clone().map(|ask| Step::Person { ask }).ok_or_else(|| "a person step needs `ask`".into()),
        "handoff" => Ok(Step::Handoff { to: s.to.clone().unwrap_or_else(|| "a stronger model".into()) }),
        other => Err(format!("unknown step `{other}`: harness:<name>, model, person or handoff")),
    }
}

fn model_step(s: &RawState, known: &Known<'_>) -> Result<ModelStep, String> {
    // (`tool_search` is there only when a connector is deferred, as `*__*` is only when one is connected.)
    if let Some(t) =
        s.tools.iter().find(|t| !t.contains('*') && *t != crate::mcp::TOOL_SEARCH && !known.tools.contains(t))
    {
        return Err(format!("no tool `{t}`"));
    }
    if let Some(p) = s.prompt.as_deref().filter(|p| !(known.fragment)(p)) {
        return Err(format!("no prompt fragment `{p}`"));
    }
    let samples = s.samples.unwrap_or(1);
    if samples == 0 {
        return Err("`samples` is at least 1".into());
    }
    Ok(ModelStep {
        contract: s.contract.clone(),
        role: s.role,
        tools: s.tools.clone(),
        prompt: s.prompt.clone(),
        effort: s.effort.as_deref().map(str::parse).transpose()?,
        max_tokens: s.max_tokens,
        samples,
        budget: s.budget,
        read_only: s.read_only,
        diagnostics: s.diagnostics,
        output: s.output,
    })
}

fn rules_of(raw: &RawFlow, problems: &mut Vec<String>) -> Vec<Rule> {
    let mut rules = Vec::new();
    for (i, r) in raw.rules.iter().enumerate() {
        let at = format!("rule {} ({} → {})", i + 1, r.from, r.to);
        if !raw.states.contains_key(&r.from) {
            problems.push(format!("{at}: no state `{}`", r.from));
        }
        let to = match r.to.as_str() {
            "done" => Target::Done,
            "stuck" => Target::Stuck,
            s if raw.states.contains_key(s) => Target::State(s.into()),
            s => {
                problems.push(format!("{at}: leads to no state `{s}`"));
                continue;
            }
        };
        let effort = match r.effort.as_deref().map(str::parse).transpose() {
            Ok(e) => e,
            Err(why) => {
                problems.push(format!("{at}: {why}"));
                None
            }
        };
        match expr::parse(&r.when) {
            Ok(when) => rules.push(Rule {
                from: r.from.clone(),
                when,
                to,
                effort,
                note: r.note.clone(),
                require_tool: r.require_tool,
            }),
            Err(why) => problems.push(format!("{at}: {why}")),
        }
    }
    rules
}

fn context_of(names: &[String], problems: &mut Vec<String>) -> Vec<ContextPart> {
    names
        .iter()
        .filter_map(|n| match n.as_str() {
            "instructions" => Some(ContextPart::Instructions),
            "memory" => Some(ContextPart::Memory),
            "repo_map" => Some(ContextPart::RepoMap),
            other => {
                problems.push(format!("context: unknown part `{other}` (instructions, memory, repo_map)"));
                None
            }
        })
        .collect()
}

/// States the start cannot reach, and states from which no end can be reached.
/// A rule that stands after an unconditional rule of its own state is never
/// taken, so it leads nowhere here either.
fn shape_problems(start: &str, states: &BTreeMap<String, Step>, rules: &[Rule]) -> Vec<String> {
    let mut problems = Vec::new();
    let live = live_rules(rules);
    let reached = reachable(start, &live);
    for name in states.keys().filter(|n| !reached.contains(n.as_str())) {
        problems.push(format!("state `{name}` cannot be reached from `{start}`"));
    }
    for name in states.keys().filter(|n| reached.contains(n.as_str())) {
        if !rules.iter().any(|r| &r.from == name) {
            problems.push(format!("state `{name}` has no rule out of it"));
        } else if !reaches_an_end(name, &live) {
            problems.push(format!("state `{name}` has no path to `done` or `stuck`"));
        }
    }
    problems
}

/// The rules that can be taken: of each state, those up to its first
/// unconditional one ([`Flow::next`] takes the first that holds). A condition
/// that plainly always holds (`x | !x`) is unconditional too.
fn live_rules(rules: &[Rule]) -> Vec<&Rule> {
    let mut closed: BTreeSet<&str> = BTreeSet::new();
    let mut live = Vec::new();
    for r in rules {
        if closed.contains(r.from.as_str()) {
            continue;
        }
        if always_holds(&r.when) {
            closed.insert(&r.from);
        }
        live.push(r);
    }
    live
}

/// Whether `e` holds whatever the facts are, as far as its form shows: `true`,
/// a condition joined by `|` with its own negation, and what `&`, `|` and `!`
/// make of those. Not a solver: a tautology of another form is not seen.
fn always_holds(e: &Expr) -> bool {
    match e {
        Expr::Fact(name) => name == "true",
        Expr::Compare(..) => false,
        Expr::Not(e) => never(e),
        Expr::And(a, b) => always_holds(a) && always_holds(b),
        Expr::Or(a, b) => always_holds(a) || always_holds(b) || opposite(a, b),
    }
}

/// Whether `e` plainly never holds: the mirror of [`always_holds`].
fn never(e: &Expr) -> bool {
    match e {
        Expr::Fact(_) | Expr::Compare(..) => false,
        Expr::Not(e) => always_holds(e),
        Expr::And(a, b) => never(a) || never(b) || opposite(a, b),
        Expr::Or(a, b) => never(a) && never(b),
    }
}

/// Whether exactly one of the two holds: one is the other negated, or they
/// compare one counter with one number by opposite operators.
fn opposite(a: &Expr, b: &Expr) -> bool {
    use expr::Op;
    match (a, b) {
        (Expr::Not(n), other) | (other, Expr::Not(n)) if **n == *other => true,
        (Expr::Compare(name, op, n), Expr::Compare(other, against, m)) => {
            name == other
                && n == m
                && matches!(
                    (op, against),
                    (Op::Lt, Op::Ge)
                        | (Op::Ge, Op::Lt)
                        | (Op::Le, Op::Gt)
                        | (Op::Gt, Op::Le)
                        | (Op::Eq, Op::Ne)
                        | (Op::Ne, Op::Eq)
                )
        }
        _ => false,
    }
}

fn reachable<'a>(start: &'a str, rules: &[&'a Rule]) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::from([start]);
    let mut queue = vec![start];
    while let Some(s) = queue.pop() {
        for r in rules.iter().filter(|r| r.from == s) {
            if let Target::State(t) = &r.to
                && seen.insert(t.as_str())
            {
                queue.push(t);
            }
        }
    }
    seen
}

fn reaches_an_end(from: &str, rules: &[&Rule]) -> bool {
    let reached = reachable(from, rules);
    rules.iter().any(|r| reached.contains(r.from.as_str()) && matches!(r.to, Target::Done | Target::Stuck))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_accepts_what_its_reader_can_read() {
        assert!(Output::Plan.accepts(r#"[{"goal":"rename","files":["a.rs"]}]"#));
        assert!(Output::Plan.accepts("Here is the plan:\n[{\"goal\":\"rename\"}]"), "its reader finds the list");
        assert!(!Output::Plan.accepts("I would rename foo in a.rs first.") && !Output::Plan.accepts("[]"));
        assert!(Output::Scope.accepts(r#"["a.rs"]"#) && Output::Scope.accepts("[]"));
        assert!(Output::Scope.accepts(r#" {"changes_only": true} "#));
        assert!(!Output::Scope.accepts("The code is in a.rs.") && !Output::Scope.accepts(r#"{"changes_only": false}"#));
        let plan = r#"{"files":["a.rs"],"acceptance":["x"],"check":"cargo test","approach":"change","reason":"r"}"#;
        assert!(Output::ChangePlan.accepts(plan));
        assert!(!Output::ChangePlan.accepts(&format!("```json\n{plan}\n```")), "its reader takes exact JSON only");
        // Every schema names the fields its reader requires.
        for output in [Output::Plan, Output::Scope, Output::ChangePlan] {
            assert!(output.schema().is_object() && !output.name().is_empty());
        }
        let required = Output::ChangePlan.schema()["required"].clone();
        assert_eq!(required, serde_json::json!(["files", "acceptance", "check", "approach", "reason"]));
    }

    fn known_tools() -> Vec<String> {
        vec!["edit".into(), "read".into()]
    }

    fn check(text: &str) -> Result<Flow, FlowError> {
        let tools = known_tools();
        compile("t", text, &Known { tools: &tools, fragment: &|f| f == "fix.md" })
    }

    const GOOD: &str = r#"
        name = "t"
        system = "fix.md"
        start = "check"
        [states.check]
        step = "harness:check"
        [states.edit]
        step = "model"
        tools = ["edit"]
        effort = "medium"
        [[rules]]
        from = "check"
        when = "check.passes"
        to = "done"
        [[rules]]
        from = "check"
        to = "edit"
        [[rules]]
        from = "edit"
        when = "turns >= 8"
        to = "stuck"
        [[rules]]
        from = "edit"
        to = "check"
        effort = "high"
    "#;

    #[test]
    fn a_good_flow_compiles_and_picks_the_first_matching_rule() {
        let flow = check(GOOD).unwrap();
        assert_eq!(flow.start, "check");
        let mut f = facts::Facts::default();
        assert_eq!(flow.next("check", &f).unwrap().to, Target::State("edit".into()));
        f.set("check.passes");
        assert_eq!(flow.next("check", &f).unwrap().to, Target::Done);
        assert_eq!(flow.next("edit", &f).unwrap().effort, Some(Effort::High));
    }

    fn problems(text: &str) -> String {
        match check(text) {
            Err(FlowError::Invalid { problems, .. }) => problems.join("\n"),
            other => panic!("expected problems, got {other:?}"),
        }
    }

    #[test]
    fn incomplete_model_contracts_are_rejected_before_execution() {
        for field in ["inputs", "action", "outputs"] {
            let mut contract = serde_json::json!({"inputs":"source", "action":"inspect", "outputs":"report"});
            contract[field] = serde_json::json!(" ");
            let text = GOOD.replace(
                "step = \"model\"",
                &format!(
                    "step = \"model\"\ncontract = {{ inputs = {:?}, action = {:?}, outputs = {:?} }}",
                    contract["inputs"].as_str().unwrap(),
                    contract["action"].as_str().unwrap(),
                    contract["outputs"].as_str().unwrap()
                ),
            );
            assert!(problems(&text).contains("nonempty inputs, action and outputs"));
        }
    }

    #[test]
    fn names_that_do_not_resolve_are_reported() {
        let bad = GOOD
            .replace(r#"tools = ["edit"]"#, r#"tools = ["shell"]"#)
            .replace(
                r#"to = "check"
        effort"#,
                r#"to = "nowhere"
        effort"#,
            )
            .replace("harness:check", "harness:test");
        let found = problems(&bad);
        assert!(found.contains("no tool `shell`"), "{found}");
        assert!(found.contains("leads to no state `nowhere`"), "{found}");
        assert!(found.contains("no harness step `test`"), "{found}");
        assert!(problems(&GOOD.replace(r#"start = "check""#, r#"start = "begin""#)).contains("start: no state"));
        assert!(problems(&GOOD.replace("turns >= 8", "turnz >= 8")).contains("unknown fact `turnz`"));
    }

    #[test]
    fn shape_errors_are_reported() {
        let unreachable = format!(
            "{GOOD}\n[states.lonely]\nstep = \"harness:gather\"\n[[rules]]\nfrom = \"lonely\"\nto = \"done\"\n"
        );
        assert!(problems(&unreachable).contains("`lonely` cannot be reached"));
        let endless = GOOD
            .replace(
                r#"when = "check.passes"
        to = "done""#,
                r#"when = "check.passes"
        to = "edit""#,
            )
            .replace(
                r#"when = "turns >= 8"
        to = "stuck""#,
                r#"when = "turns >= 8"
        to = "check""#,
            );
        assert!(problems(&endless).contains("no path to `done` or `stuck`"));
        assert!(matches!(check("name = 1"), Err(FlowError::Syntax { .. })));
    }

    #[test]
    fn an_end_behind_an_earlier_unconditional_rule_of_the_same_state_is_no_way_out() {
        let shadowed = r#"
            name = "t"
            system = "fix.md"
            start = "check"
            [states.check]
            step = "harness:check"
            [[rules]]
            from = "check"
            to = "check"
            [[rules]]
            from = "check"
            to = "done"
        "#;
        assert!(problems(shadowed).contains("state `check` has no path to `done` or `stuck`"));
        // A condition on the first rule leaves the second one live.
        let guarded = shadowed.replacen("to = \"check\"", "when = \"check.fails\"\n            to = \"check\"", 1);
        check(&guarded).unwrap();
        // A state entered only by a shadowed rule is not reached.
        let dead_entry = GOOD.replace(
            r#"from = "check"
        when = "check.passes"
        to = "done""#,
            r#"from = "check"
        to = "done""#,
        );
        assert!(problems(&dead_entry).contains("state `edit` cannot be reached from `check`"));
    }

    #[test]
    fn an_end_behind_a_condition_that_always_holds_is_no_way_out() {
        let shadowed = r#"
            name = "t"
            system = "fix.md"
            start = "check"
            [states.check]
            step = "harness:check"
            [[rules]]
            from = "check"
            when = "WHEN"
            to = "check"
            [[rules]]
            from = "check"
            to = "done"
        "#;
        for when in [
            "check.passes | !check.passes",
            "!check.passes | check.passes",
            "check.fails | (check.passes | !check.passes)",
            "turns < 3 | turns >= 3",
            "turns == 3 || turns != 3",
            "!(check.passes & !check.passes)",
            "(check.passes | !check.passes) & true",
        ] {
            let found = problems(&shadowed.replace("WHEN", when));
            assert!(found.contains("state `check` has no path to `done` or `stuck`"), "{when}: {found}");
        }
        // Conditions that only look alike leave the second rule live.
        for when in ["check.passes | !check.fails", "turns < 3 | turns >= 4", "check.passes & !check.passes"] {
            check(&shadowed.replace("WHEN", when)).unwrap_or_else(|e| panic!("{when}: {e}"));
        }
    }

    #[test]
    fn a_prompt_on_a_person_or_a_handoff_step_is_refused_by_name() {
        let asked = format!(
            "{GOOD}\n[states.ask]\nstep = \"person\"\nask = \"Which one?\"\nprompt = \"fix.md\"\n[[rules]]\nfrom = \"ask\"\nto = \"done\"\n"
        );
        assert!(problems(&asked).contains("state `ask`: a person step takes no `prompt`"), "{}", problems(&asked));
        let passed = asked.replace("step = \"person\"\nask = \"Which one?\"", "step = \"handoff\"");
        assert!(problems(&passed).contains("state `ask`: a handoff step takes no `prompt`"), "{}", problems(&passed));
        // The model step keeps its prompt.
        check(&GOOD.replace("step = \"model\"", "step = \"model\"\nprompt = \"fix.md\"")).unwrap();
    }

    #[test]
    fn a_prompt_or_an_output_on_a_harness_step_is_refused_by_name() {
        let prompted = GOOD.replace("step = \"harness:check\"", "step = \"harness:check\"\nprompt = \"missing.md\"");
        assert!(problems(&prompted).contains("state `check`: a harness step takes no `prompt`"));
        let shaped = GOOD.replace("step = \"harness:check\"", "step = \"harness:check\"\noutput = \"plan\"");
        assert!(problems(&shaped).contains("state `check`: a harness step takes no `output`"));
    }
}
