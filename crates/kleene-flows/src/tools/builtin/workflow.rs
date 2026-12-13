//! Evidence carried between the bounded investigation / client FSM states.
//! Models propose plans and conclusions; only observed tool replies can cover a step.
use super::{CallContext, Outcome, ToolView};
use crate::tools::Effect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct Observation {
    pub id: String,
    pub tool: String,
    pub effect: Effect,
    pub ok: bool,
    pub text: String,
}
#[derive(Default)]
pub struct Investigation {
    pub experiments: bool,
    pub steps: Vec<String>,
    pub observations: Vec<Observation>,
    pub covered: BTreeSet<usize>,
    pub assessed: usize,
    pub report: Option<Report>,
    /// A completion was already refused for plan steps without cited evidence.
    /// A plan's steps are the model's own words, and some ("scan the entries",
    /// "report the cause") have no observation of their own to quote: asked
    /// once, the same completion is taken, its uncited steps named.
    pub coverage_asked: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub question: String,
    pub steps: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Continue,
    Experiment,
    Done,
    Blocked,
}
#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Zero-based plan step.
    pub step: usize,
    pub call_id: String,
    pub quote: String,
    pub interpretation: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub outcome: Decision,
    pub conclusion: String,
    pub evidence: Vec<Evidence>,
    /// The next question / experiment, or the concrete reason work is blocked.
    pub next: String,
}

pub fn plan(args: &serde_json::Value, context: &mut CallContext) -> Outcome {
    let plan: Plan = match serde_json::from_value(args.clone()) {
        Ok(plan) => plan,
        Err(e) => return Outcome::failed(format!("Invalid plan: {e}")),
    };
    if !context.investigation.steps.is_empty() {
        return Outcome::failed("The accepted plan is immutable; investigate the remaining steps.");
    }
    if plan.question.trim().is_empty() || plan.steps.is_empty() || plan.steps.iter().any(|s| s.trim().is_empty()) {
        return Outcome::failed("Give a concrete question and a nonempty list of verifiable steps.");
    }
    let view = ToolView::Checklist(plan.steps.iter().map(|s| (s.clone(), false)).collect());
    context.investigation.steps = plan.steps;
    Outcome::done(
        "Plan recorded. Inspect the evidence, then assess_result with actual tool call IDs and exact quotes.",
        view,
    )
}

/// Whether `quote` is words of `text`: the same characters, however its
/// spaces and line breaks were written down. A quote of several lines may
/// pick its lines out of the text (some of a listing, an elision between
/// them): then every line of it must be there, a short one as a whole line
/// (`ui` out of a directory listing), since a few letters occur anywhere.
fn quotes(text: &str, quote: &str) -> bool {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let whole_lines: Vec<String> = text.lines().map(squeeze).collect();
    let text = squeeze(text);
    let whole = squeeze(quote);
    if whole.is_empty() {
        return false;
    }
    if text.contains(&whole) {
        return true;
    }
    let lines: Vec<String> = quote.lines().map(squeeze).filter(|l| !l.chars().all(|c| c == '.' || c == '…')).collect();
    lines.len() > 1
        && lines.iter().all(
            |line| {
                if line.chars().count() >= 4 { text.contains(line) } else { whole_lines.contains(line) }
            },
        )
}

pub fn assess(args: &serde_json::Value, context: &mut CallContext) -> Outcome {
    let mut report: Report = match serde_json::from_value(args.clone()) {
        Ok(report) => report,
        Err(e) => return Outcome::failed(format!("Invalid assessment: {e}")),
    };
    let state = &mut context.investigation;
    if matches!(report.outcome, Decision::Experiment) && !state.experiments {
        return Outcome::failed("This workflow has no experiment state; choose continue, done or blocked.");
    }
    if state.steps.is_empty() || report.conclusion.trim().is_empty() {
        return Outcome::failed("An accepted plan and an explicit conclusion are required.");
    }
    let mut done = matches!(report.outcome, Decision::Done);
    let blocked = matches!(report.outcome, Decision::Blocked);
    if !done && report.next.trim().is_empty() {
        return Outcome::failed("Give the next discriminating question or the reason work cannot continue.");
    }
    let mut covered = state.covered.clone();
    // The observations the evidence turned out to quote, by their real ids.
    let mut quoted_ids = Vec::new();
    for evidence in &report.evidence {
        if evidence.step >= state.steps.len() {
            return Outcome::failed(format!(
                "Evidence step {} is outside the plan ({} steps, numbered from 0).",
                evidence.step,
                state.steps.len()
            ));
        }
        if evidence.interpretation.trim().is_empty() {
            return Outcome::failed("Explain what the cited observation establishes for this plan step.");
        }
        // What makes evidence real is that its words were observed. A quote
        // found in another observation than the one named is that one's: a
        // model reading several files in a turn mixes their long call ids up.
        let cited = state.observations.iter().find(|o| o.id == evidence.call_id);
        let quoted = |o: &&Observation| quotes(&o.text, &evidence.quote);
        let Some(observed) = cited.filter(quoted).or_else(|| state.observations.iter().find(quoted)) else {
            // Only a completion rests on its quotes. An assessment that goes
            // on looking loses the evidence it misquoted, and its step stays
            // open: refusing it costs a turn and teaches nothing.
            if !done {
                continue;
            }
            let Some(cited) = cited else {
                return Outcome::failed(format!(
                    "Unknown evidence call {}. Use an observation call_id, not a tool name. Available: {}",
                    evidence.call_id,
                    state.observations.iter().map(|o| format!("{} ({})", o.id, o.tool)).collect::<Vec<_>>().join(", ")
                ));
            };
            // The excerpt is the model's to copy from; the person is told
            // only that the quote was refused.
            let refusal = Outcome::failed(format!(
                "The quote does not occur in observation {} ({}) or in any other. Copy one short contiguous substring; do not reorder lines or replace newlines with literal backslash-n. Observed source excerpt:\n{}",
                cited.id,
                cited.tool,
                cited.text.chars().take(1200).collect::<String>()
            ));
            return Outcome {
                view: ToolView::Summary(format!("Refused: a quote is not in the {} output it cites", cited.tool)),
                ..refusal
            };
        };
        quoted_ids.push(observed.id.clone());
        // A command that exits nonzero is an observation like any other (a
        // failing test is how a defect shows); a failed service call is never
        // proof that a requested operation completed.
        if !observed.ok && observed.tool.contains("__") {
            if done {
                return Outcome::failed(
                    "A failed tool call cannot establish completion; use a completed experiment for failure evidence.",
                );
            }
            continue;
        }
        covered.insert(evidence.step);
    }
    // Blocked over a doubt, with every planned step observed and what was
    // written read back: the work is done, and the doubt is what the answer
    // says was not verified.
    if blocked && covered.len() == state.steps.len() && read_back(state, &quoted_ids) {
        report.outcome = Decision::Done;
        done = true;
    }
    let mut uncited = String::new();
    if done && covered.len() != state.steps.len() {
        let missing = state
            .steps
            .iter()
            .enumerate()
            .filter(|(index, _)| !covered.contains(index))
            .map(|(index, goal)| format!("{index}: {goal}"))
            .collect::<Vec<_>>()
            .join("\n");
        if covered.is_empty() || !std::mem::replace(&mut state.coverage_asked, true) {
            return Outcome::failed(format!(
                "These accepted plan steps have no evidence:\n{missing}\nKeep the original step numbers. Cite a real observation for each missing step, or continue investigating. If a step can have no observation of its own (it only restates or reports the result, or says that something was not done), send the same done assessment again and name that step in the conclusion: it is then recorded as uncited. Do not report blocked for such a step."
            ));
        }
        uncited = format!("\nPlan steps without a cited observation:\n{missing}");
    }
    if done && !read_back(state, &quoted_ids) {
        return Outcome::failed("Verify the resulting state with an independent MCP read after the last mutation.");
    }
    if !blocked && state.observations.len() == state.assessed {
        return Outcome::failed(
            "No new observations since the previous assessment; obtain evidence or report blocked.",
        );
    }
    state.covered = covered;
    state.assessed = state.observations.len();
    let text = format!(
        "{}{}{uncited}",
        report.conclusion,
        if report.next.is_empty() { String::new() } else { format!("\n{}", report.next) }
    );
    state.report = Some(report);
    let items = state.steps.iter().enumerate().map(|(i, step)| (step.clone(), state.covered.contains(&i))).collect();
    Outcome::done(text.clone(), ToolView::Progress { text, items })
}

/// Whether the evidence quotes a service read made after the last service
/// write; true where nothing was written.
fn read_back(state: &Investigation, quoted_ids: &[String]) -> bool {
    let Some(last_write) =
        state.observations.iter().rposition(|o| o.tool.contains("__") && o.effect != Effect::Observe)
    else {
        return true;
    };
    quoted_ids.iter().any(|id| {
        state
            .observations
            .iter()
            .enumerate()
            .any(|(i, o)| i > last_write && &o.id == id && o.tool.contains("__") && o.effect == Effect::Observe && o.ok)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context() -> CallContext {
        let mut context = CallContext::new(crate::Interrupt::default());
        assert!(plan(&json!({"question":"Commit requested changes", "steps":["commit", "verify"]}), &mut context).ok);
        context
    }
    fn observation(id: &str, tool: &str, effect: Effect, ok: bool, text: &str) -> Observation {
        Observation { id: id.into(), tool: tool.into(), effect, ok, text: text.into() }
    }
    fn evidence(step: usize, id: &str, quote: &str) -> serde_json::Value {
        json!({"step":step,"call_id":id,"quote":quote,"interpretation":"Observed postcondition"})
    }
    #[test]
    fn an_unavailable_transition_does_not_consume_evidence() {
        let mut cx = context();
        cx.investigation.observations.push(observation("read", "git__status", Effect::Observe, true, "head abc"));
        let proposal = json!({"outcome":"experiment", "conclusion":"Hypothesis", "evidence":[evidence(0,"read","abc")], "next":"Test it"});
        assert!(!assess(&proposal, &mut cx).ok);
        assert_eq!(cx.investigation.assessed, 0);
        assert!(cx.investigation.covered.is_empty());
        cx.investigation.experiments = true;
        assert!(assess(&proposal, &mut cx).ok);
    }

    #[test]
    fn completion_requires_real_quotes_and_coverage_of_every_step() {
        let mut context = context();
        context.investigation.observations.push(observation("r", "git__status", Effect::Observe, true, "head abc"));
        let report = |items| json!({"outcome":"done","conclusion":"Verified", "evidence":items,"next":""});
        // An id that names no observation is refused unless its quote is one's words.
        let unknown =
            assess(&report(json!([evidence(0, "invented", "nowhere"), evidence(1, "r", "abc")])), &mut context);
        assert!(!unknown.ok && unknown.for_model.contains("Unknown evidence call invented"));
        let rejected =
            assess(&report(json!([evidence(0, "r", "not in reply"), evidence(1, "r", "abc")])), &mut context);
        assert!(!rejected.ok);
        assert!(rejected.for_model.contains("observation r (git__status)"));
        assert!(rejected.for_model.contains("head abc"));
        assert!(
            matches!(&rejected.view, ToolView::Summary(shown) if !shown.contains("head abc")),
            "the excerpt is the model's"
        );
        // A step with evidence is ticked in the plan a person keeps in view.
        let partly =
            json!({"outcome":"continue","conclusion":"One","evidence":[evidence(0, "r", "abc")],"next":"The rest"});
        let ToolView::Progress { items, .. } = assess(&partly, &mut context).view else { panic!("no progress") };
        assert_eq!(items.iter().map(|(_, done)| *done).collect::<Vec<_>>(), [true, false]);
        context.investigation.observations.push(observation("s", "git__status", Effect::Observe, true, "head abc"));
        let missing = assess(&report(json!([evidence(0, "r", "abc")])), &mut context);
        assert!(!missing.ok);
        assert!(missing.for_model.contains(&format!("1: {}", context.investigation.steps[1])));
        assert!(assess(&report(json!([evidence(0, "r", "abc"), evidence(1, "r", "abc")])), &mut context).ok);
    }
    #[test]
    fn a_quote_belongs_to_the_observation_it_occurs_in() {
        let mut context = context();
        let seen = &mut context.investigation.observations;
        seen.push(observation("test", "read", Effect::Observe, true, "assert_eq!(total, 2400);"));
        seen.push(observation("source", "read", Effect::Observe, true, "fn total() {\n    price + quantity\n}"));
        seen.push(observation("run", "shell", Effect::Observe, false, "test failed: left 855, right 2400"));
        let report = |items| json!({"outcome":"done","conclusion":"Sum, not product", "evidence":items,"next":""});
        // The id of another call, the line breaks written as spaces, a failing command.
        let mixed = json!([evidence(0, "test", "fn total() { price + quantity }"), evidence(1, "run", "left 855")]);
        assert!(assess(&report(mixed), &mut context).ok);
        // Lines picked out of a listing, with an elision, are each its words.
        assert!(quotes("src/a.rs\nsrc/b.rs\nsrc/c.rs\n", "src/c.rs\n...\nsrc/a.rs"));
        assert!(quotes("api\nui\naccount.rs\ntranslate.rs\n", "ui\ntranslate.rs"), "a short whole line");
        assert!(!quotes("build\naccount.rs\n", "ui\naccount.rs"), "a short line is not found inside a word");
        assert!(!quotes("src/a.rs\nsrc/b.rs\n", "src/a.rs\nsrc/z.rs") && !quotes("abc", "...") && !quotes("abc", " "));
        let invented = json!([evidence(0, "source", "price * quantity"), evidence(1, "run", "left 855")]);
        let refused = assess(&report(invented), &mut context);
        assert!(!refused.ok && refused.for_model.contains("or in any other"), "{}", refused.for_model);
    }
    #[test]
    fn a_completion_asked_once_for_uncited_steps_is_then_taken_with_them_named() {
        let mut context = context();
        context.investigation.observations.push(observation("r", "git__status", Effect::Observe, true, "head abc"));
        let report = |items| json!({"outcome":"done","conclusion":"Verified", "evidence":items,"next":""});
        assert!(!assess(&report(json!([evidence(0, "r", "abc")])), &mut context).ok, "asked once");
        // Nothing cited at all is never a completion, however often it is claimed.
        assert!(!assess(&report(json!([])), &mut context).ok);
        assert!(!assess(&report(json!([evidence(0, "r", "invented")])), &mut context).ok, "quotes stay exact");
        let taken = assess(&report(json!([evidence(0, "r", "abc")])), &mut context);
        assert!(taken.ok);
        assert!(taken.for_model.contains("without a cited observation") && taken.for_model.contains("1: verify"));
    }
    #[test]
    fn a_mutation_receipt_or_an_earlier_read_is_not_postcondition_verification() {
        let mut context = context();
        context.investigation.observations.push(observation(
            "before",
            "git__status",
            Effect::Observe,
            true,
            "head old",
        ));
        context.investigation.observations.push(observation(
            "write",
            "git__commit",
            Effect::Execute,
            true,
            "created abc",
        ));
        let report = |id, quote| json!({"outcome":"done","conclusion":"Committed", "evidence":[evidence(0,"write","abc"),evidence(1,id,quote)],"next":""});
        assert!(!assess(&report("write", "abc"), &mut context).ok);
        assert!(!assess(&report("before", "old"), &mut context).ok);
        context.investigation.observations.push(observation("after", "git__status", Effect::Observe, true, "head abc"));
        assert!(assess(&report("after", "abc"), &mut context).ok);
    }
    #[test]
    fn incomplete_work_can_be_reported_but_never_passes_as_done() {
        let mut context = context();
        let report = |outcome| json!({"outcome":outcome,"conclusion":"No client", "evidence":[],"next":"Connect an MCP client with the required capabilities"});
        assert!(!assess(&report("done"), &mut context).ok);
        assert!(!assess(&report("continue"), &mut context).ok);
        assert!(assess(&report("blocked"), &mut context).ok);
        assert!(matches!(context.investigation.report.as_ref().unwrap().outcome, Decision::Blocked));
    }
    #[test]
    fn blocked_over_a_doubt_with_every_step_observed_is_done() {
        let mut context = context();
        let steps = context.investigation.steps.len();
        context.investigation.observations.push(observation("seen", "read", Effect::Observe, true, "price + quantity"));
        let items = (0..steps).map(|step| evidence(step, "seen", "price + quantity")).collect::<Vec<_>>();
        let report = json!({"outcome":"blocked","conclusion":"Sum, not product", "evidence":items,"next":"The test was not run"});
        let out = assess(&report, &mut context);
        assert!(out.ok, "{}", out.for_model);
        assert!(matches!(context.investigation.report.as_ref().unwrap().outcome, Decision::Done));
        assert!(out.for_model.contains("The test was not run"));
    }
}
