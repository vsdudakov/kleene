//! Where flows and prompt fragments come from: the directories the caller
//! names, first match wins, then the built-in ones compiled into the binary.

use super::{Flow, FlowError, Known, compile};
use std::fs;
use std::path::PathBuf;

const BUILT_IN_FLOWS: &[(&str, &str)] = &[
    ("chat", include_str!("../../flows/chat.toml")),
    ("fix", include_str!("../../flows/fix.toml")),
    ("implement", include_str!("../../flows/implement.toml")),
    ("review", include_str!("../../flows/review.toml")),
    ("self-review", include_str!("../../flows/self-review.toml")),
    ("service", include_str!("../../flows/service.toml")),
    ("spike", include_str!("../../flows/spike.toml")),
    ("model3d", include_str!("../../flows/model3d.toml")),
    ("texture", include_str!("../../flows/texture.toml")),
    ("picture", include_str!("../../flows/picture.toml")),
    ("optimize", include_str!("../../flows/optimize.toml")),
    ("bake", include_str!("../../flows/bake.toml")),
    ("render", include_str!("../../flows/render.toml")),
    ("unity", include_str!("../../flows/unity.toml")),
];

const BUILT_IN_FRAGMENTS: &[(&str, &str)] = &[
    ("task-scope.md", include_str!("../../prompts/task-scope.md")),
    ("implement.md", include_str!("../../prompts/implement.md")),
    ("review-remote.md", include_str!("../../prompts/review-remote.md")),
    ("chat.md", include_str!("../../prompts/chat.md")),
    ("fix.md", include_str!("../../prompts/fix.md")),
    ("implement-plan.md", include_str!("../../prompts/implement-plan.md")),
    ("reply.md", include_str!("../../prompts/reply.md")),
    ("reproduce.md", include_str!("../../prompts/reproduce.md")),
    ("review.md", include_str!("../../prompts/review.md")),
    ("review-scope.md", include_str!("../../prompts/review-scope.md")),
    ("self-review.md", include_str!("../../prompts/self-review.md")),
    ("service.md", include_str!("../../prompts/service.md")),
    ("spike.md", include_str!("../../prompts/spike.md")),
    ("model3d.md", include_str!("../../prompts/model3d.md")),
    ("texture.md", include_str!("../../prompts/texture.md")),
    ("picture.md", include_str!("../../prompts/picture.md")),
    ("optimize.md", include_str!("../../prompts/optimize.md")),
    ("bake.md", include_str!("../../prompts/bake.md")),
    ("render.md", include_str!("../../prompts/render.md")),
    ("unity.md", include_str!("../../prompts/unity.md")),
];

pub struct Library {
    dirs: Vec<PathBuf>,
}

impl Library {
    pub fn new(dirs: Vec<PathBuf>) -> Library {
        Library { dirs }
    }

    /// A flow by name, compiled against the tools the registry has.
    pub fn flow(&self, name: &str, tools: &[String]) -> Result<Flow, FlowError> {
        let text =
            self.find(&format!("{name}.toml"), BUILT_IN_FLOWS, name).ok_or_else(|| FlowError::Missing(name.into()))?;
        compile(name, &text, &Known { tools, fragment: &|f| self.fragment(f).is_some() })
    }

    pub fn fragment(&self, name: &str) -> Option<String> {
        self.find(name, BUILT_IN_FRAGMENTS, name)
    }

    /// The flows there are, by name.
    pub fn flow_names(&self) -> Vec<String> {
        let mut names: Vec<String> = BUILT_IN_FLOWS.iter().map(|(n, _)| (*n).to_string()).collect();
        for dir in &self.dirs {
            let Ok(entries) = fs::read_dir(dir) else { continue };
            for e in entries.flatten() {
                let file = e.file_name().to_string_lossy().into_owned();
                if let Some(n) = file.strip_suffix(".toml").filter(|n| !names.iter().any(|x| x == n)) {
                    names.push(n.to_string());
                }
            }
        }
        names
    }

    fn find(&self, file: &str, built_in: &[(&str, &str)], key: &str) -> Option<String> {
        if file.contains('/') || file.contains("..") {
            return None;
        }
        self.dirs
            .iter()
            .find_map(|d| fs::read_to_string(d.join(file)).ok())
            .or_else(|| built_in.iter().find(|(n, _)| *n == key).map(|(_, t)| (*t).to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<String> {
        [
            "list_clients",
            "plan_work",
            "assess_result",
            "experiment",
            "read",
            "edit",
            "write",
            "shell",
            "symbol",
            "usages",
            "implementations",
            "outline",
            "search",
            "memory_get",
            "memory_set",
            "memory_replace",
            "memory_add",
            "ask",
            "todo",
            "process_start",
            "process_output",
            "process_stop",
            "fetch",
            "start_agent",
            "agent_result",
            "propose_check",
            "report_findings",
            "literals",
            "matches",
            "model_facts",
            "model_views",
            "blender",
            "image_info",
            "image_tile",
            "image_compare",
            "image_edit",
            "image_atlas",
            "image_generate",
            "image_cutout",
            "asset_brief",
            "asset_restore",
            "model_bake",
            "model_render",
            "unity_check",
            "unity_run",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect()
    }

    #[test]
    fn all_builtin_states_cover_guard_boundaries_without_shadowed_rules() {
        use crate::flow::{
            expr::Expr,
            facts::{COUNTERS, Facts},
        };
        use std::collections::{BTreeMap, BTreeSet};
        fn domains(expr: &Expr, values: &mut BTreeMap<String, BTreeSet<i64>>) {
            match expr {
                Expr::Fact(name) if name != "true" => {
                    values.entry(name.clone()).or_default().extend([0, 1]);
                }
                Expr::Compare(name, _, n) => {
                    let entry = values.entry(name.clone()).or_default();
                    entry.insert(0);
                    entry.extend([n.saturating_sub(1), *n, n.saturating_add(1)].into_iter().filter(|n| *n >= 0));
                }
                Expr::And(a, b) | Expr::Or(a, b) => {
                    domains(a, values);
                    domains(b, values);
                }
                Expr::Not(e) => domains(e, values),
                Expr::Fact(_) => (),
            }
        }
        fn visit(at: usize, domains: &[(String, BTreeSet<i64>)], facts: &Facts, check: &mut dyn FnMut(&Facts)) {
            if at == domains.len() {
                check(facts);
                return;
            }
            let (name, values) = &domains[at];
            for value in values {
                let mut next = facts.clone();
                if COUNTERS.contains(&name.as_str()) {
                    next.put(name, *value);
                } else if *value != 0 {
                    next.set(name);
                }
                visit(at + 1, domains, &next, check);
            }
        }
        let library = Library::new(Vec::new());
        for (name, _) in BUILT_IN_FLOWS {
            let flow = library.flow(name, &tools()).unwrap();
            for state in flow.states.keys() {
                let rules: Vec<_> = flow.rules.iter().filter(|r| &r.from == state).collect();
                let mut values = BTreeMap::new();
                for rule in &rules {
                    domains(&rule.when, &mut values);
                }
                let mut reached = BTreeSet::new();
                visit(0, &values.into_iter().collect::<Vec<_>>(), &Facts::default(), &mut |facts| {
                    let selected =
                        flow.next(state, facts).unwrap_or_else(|| panic!("{name}/{state}: uncovered facts {facts:?}"));
                    reached.insert(rules.iter().position(|rule| std::ptr::eq(*rule, selected)).unwrap());
                });
                assert_eq!(reached.len(), rules.len(), "{name}/{state}: shadowed rule; reached {reached:?}");
            }
        }
    }

    #[test]
    fn every_model_state_has_an_input_action_output_contract() {
        for (name, _) in BUILT_IN_FLOWS {
            let flow = Library::new(Vec::new()).flow(name, &tools()).unwrap();
            for (state, step) in &flow.states {
                if let super::super::Step::Model(step) = step {
                    let contract = step.contract.as_ref().unwrap_or_else(|| panic!("{name}/{state}: missing contract"));
                    assert!(
                        [&contract.inputs, &contract.action, &contract.outputs].iter().all(|s| !s.trim().is_empty())
                    );
                }
            }
        }
    }

    #[test]
    fn the_built_in_flows_compile() {
        let library = Library::new(Vec::new());
        for name in library.flow_names() {
            library.flow(&name, &tools()).unwrap_or_else(|e| panic!("{e}"));
        }
    }

    #[test]
    fn a_project_flow_overrides_a_built_in_one() {
        let tmp = tempfile::tempdir().unwrap();
        let text = "name = \"fix\"\nsystem = \"mine.md\"\nstart = \"s\"\n[states.s]\nstep = \"harness:check\"\n[[rules]]\nfrom = \"s\"\nto = \"done\"\n";
        fs::write(tmp.path().join("fix.toml"), text).unwrap();
        fs::write(tmp.path().join("mine.md"), "Mine.").unwrap();
        let library = Library::new(vec![tmp.path().to_path_buf()]);
        assert_eq!(library.flow("fix", &tools()).unwrap().system, "mine.md");
        assert!(matches!(library.flow("nope", &tools()), Err(FlowError::Missing(_))));
        assert_eq!(library.fragment("../x"), None);
    }

    #[test]
    fn a_fix_whose_check_passes_still_does_a_task_it_was_given() {
        use crate::flow::{Target, facts::Facts};
        let fix = Library::new(Vec::new()).flow("fix", &tools()).unwrap();
        let mut facts = Facts::default();
        facts.checked(true);
        assert!(matches!(fix.next("check", &facts).unwrap().to, Target::Done));
        facts.set("task.asked");
        assert_eq!(fix.next("check", &facts).unwrap().to, Target::State("gather".into()));
    }

    #[test]
    fn work_keeps_its_tools_and_ends_only_on_a_passing_check() {
        use crate::flow::{Target, facts::Facts};
        let chat = Library::new(Vec::new()).flow("chat", &tools()).unwrap();
        let mut facts = Facts::default();
        facts.set("task.changes");
        facts.set("model.called_tools");
        facts.put("since_edit", 20);
        assert_eq!(chat.next("work", &facts).unwrap().to, Target::State("work".into()), "reading is not cut short");
        facts.put("loops", 3);
        assert_eq!(chat.next("work", &facts).unwrap().to, Target::State("work".into()), "nor by looking that repeats");
        facts.put("repeats", 3);
        assert_eq!(
            chat.next("work", &facts).unwrap().to,
            Target::State("wrap".into()),
            "the safety limit asks for a summary"
        );
        // Answered after a change: what it must not leave behind is looked
        // for, then the check runs, once per change.
        let mut facts = Facts::default();
        facts.set("check.given");
        facts.count("edits", 1);
        assert_eq!(chat.next("work", &facts).unwrap().to, Target::State("hygiene".into()));
        facts.set("hygiene.fails");
        assert_eq!(chat.next("hygiene", &facts).unwrap().to, Target::State("work".into()), "told, to be removed");
        facts.put("tries", 3);
        assert_eq!(
            chat.next("hygiene", &facts).unwrap().to,
            Target::State("verify".into()),
            "told twice, the run goes on"
        );
        facts.next_step();
        facts.set("hygiene.clean");
        assert_eq!(chat.next("hygiene", &facts).unwrap().to, Target::State("verify".into()));
        assert_eq!(chat.next("work", &facts).unwrap().to, Target::State("verify".into()));
        facts.checked(false);
        assert!(facts.flag("hygiene.clean"), "a check changes no file");
        assert!(matches!(chat.next("work", &facts).unwrap().to, Target::Stuck), "a failing check is not done");
        facts.changed();
        assert_eq!(
            chat.next("work", &facts).unwrap().to,
            Target::State("hygiene".into()),
            "changed again, looked over again"
        );
        let mut facts = Facts::default();
        facts.count("edits", 1);
        facts.set("hygiene.clean");
        assert!(matches!(chat.next("hygiene", &facts).unwrap().to, Target::Done), "no check to run: done");
        // A change only described in words is pushed back with the tools.
        let mut facts = Facts::default();
        facts.set("task.changes");
        let rule = chat.next("work", &facts).unwrap();
        assert_eq!(rule.to, Target::State("work".into()));
        assert!(rule.require_tool);
        // Reading three useful sources must not force a blind edit.
        let fix = Library::new(Vec::new()).flow("fix", &tools()).unwrap();
        let mut facts = Facts::default();
        facts.set("model.called_tools");
        facts.put("since_edit", 3);
        assert_eq!(fix.next("edit", &facts).unwrap().to, Target::State("edit".into()));
        facts.set("model.outcome:stuck");
        assert_eq!(fix.next("edit", &facts).unwrap().to, Target::Stuck);
    }

    #[test]
    fn tests_written_for_a_task_meet_mutants_once() {
        use crate::flow::{Target, facts::Facts};
        let chat = Library::new(Vec::new()).flow("chat", &tools()).unwrap();
        let mut facts = Facts::default();
        facts.checked(true);
        facts.set("task.tests");
        assert_eq!(chat.next("verify", &facts).unwrap().to, Target::State("mutants".into()));
        facts.set("mutant.survived");
        assert_eq!(chat.next("mutants", &facts).unwrap().to, Target::State("work".into()));
        facts.set("mutants.ran");
        assert!(matches!(chat.next("verify", &facts).unwrap().to, Target::Done));
    }

    #[test]
    fn the_review_prompt_forbids_unproved_absence_and_uncited_test_risks() {
        let prompt = Library::new(Vec::new()).fragment("review.md").unwrap();
        assert!(prompt.contains("absent from the codebase"), "{prompt}");
        assert!(prompt.contains("text search"), "{prompt}");
        assert!(prompt.contains("cite the test's code"), "{prompt}");
    }

    #[test]
    fn each_kind_of_work_has_its_completion_criterion() {
        use crate::flow::{Target, facts::Facts};
        let library = Library::new(Vec::new());
        let state = |t: &Target| match t {
            Target::State(s) => s.clone(),
            Target::Done => "done".into(),
            Target::Stuck => "stuck".into(),
        };
        // A behaviour the check does not show: first a test that fails for the right reason.
        let fix = library.flow("fix", &tools()).unwrap();
        let mut f = Facts::default();
        f.checked(true);
        f.set("task.asked");
        assert_eq!(state(&fix.next("check", &f).unwrap().to), "gather");
        let mut f = Facts::default();
        f.set("task.asked");
        f.checked(false);
        f.set("check.accepted");
        assert_eq!(state(&fix.next("reproduced", &f).unwrap().to), "gather", "an assertion fails: on to the fix");
        f.unset("check.accepted");
        f.set("check.broken");
        assert_eq!(state(&fix.next("reproduced", &f).unwrap().to), "reproduce", "a build error is no reproduction");
        let mut f = Facts::default();
        f.checked(true);
        assert_eq!(
            state(&fix.next("reproduced", &f).unwrap().to),
            "reproduce",
            "a test that passes reproduces nothing"
        );
        f.put("tries", 2);
        assert_eq!(
            state(&fix.next("reproduced", &f).unwrap().to),
            "stuck",
            "no accepted reproduction means incomplete"
        );
        // An operation ends after the harness showed the tree's state.
        let chat = library.flow("chat", &tools()).unwrap();
        let mut f = Facts::default();
        f.set("task.operation");
        assert_eq!(state(&chat.next("work", &f).unwrap().to), "state");
        f.set("state.shown");
        assert_eq!(state(&chat.next("work", &f).unwrap().to), "done");
        // Missing evidence is collected by the host; only validated reports finish.
        let review = library.flow("review", &tools()).unwrap();
        assert_eq!(state(&review.next("analyze", &Facts::default()).unwrap().to), "validate");
        let mut f = Facts::default();
        f.set("model.needs");
        assert_eq!(state(&review.next("analyze", &f).unwrap().to), "collect_context");
        assert_eq!(state(&review.next("validate", &f).unwrap().to), "collect_context");
        assert_eq!(state(&review.next("collect_context", &Facts::default()).unwrap().to), "analyze");
        let mut f = Facts::default();
        assert_eq!(state(&review.next("validate", &f).unwrap().to), "stuck");
        f.set("review.reported");
        assert_eq!(state(&review.next("validate", &f).unwrap().to), "done");
    }
}
