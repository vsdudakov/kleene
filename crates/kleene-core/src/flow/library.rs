//! Where flows and prompt fragments come from: the directories the caller
//! names, first match wins, then the built-in ones compiled into the binary.

use super::{Flow, FlowError, Known, compile};
use std::fs;
use std::path::PathBuf;

const BUILT_IN_FLOWS: &[(&str, &str)] = &[
    ("refactor", include_str!("../../flows/refactor.toml")),
    ("docs", include_str!("../../flows/docs.toml")),
    ("fix", include_str!("../../flows/fix.toml")),
    ("fix-pipeline", include_str!("../../flows/fix-pipeline.toml")),
    ("fix-finding", include_str!("../../flows/fix-finding.toml")),
    ("test-write", include_str!("../../flows/test-write.toml")),
    ("review-findings", include_str!("../../flows/review-findings.toml")),
    ("chat", include_str!("../../flows/chat.toml")),
    ("review", include_str!("../../flows/review.toml")),
    ("work", include_str!("../../flows/work.toml")),
    ("explore", include_str!("../../flows/explore.toml")),
    ("audit", include_str!("../../flows/audit.toml")),
];

const BUILT_IN_FRAGMENTS: &[(&str, &str)] = &[
    ("docs.md", include_str!("../../prompts/docs.md")),
    ("fix.md", include_str!("../../prompts/fix.md")),
    ("chat.md", include_str!("../../prompts/chat.md")),
    ("reply.md", include_str!("../../prompts/reply.md")),
    ("plan.md", include_str!("../../prompts/plan.md")),
    ("review.md", include_str!("../../prompts/review.md")),
    ("work-plan.md", include_str!("../../prompts/work-plan.md")),
    ("explore-plan.md", include_str!("../../prompts/explore-plan.md")),
    ("reproduce.md", include_str!("../../prompts/reproduce.md")),
    ("reproduce-pipeline.md", include_str!("../../prompts/reproduce-pipeline.md")),
    ("test-write.md", include_str!("../../prompts/test-write.md")),
    ("review-findings.md", include_str!("../../prompts/review-findings.md")),
    ("review-scope.md", include_str!("../../prompts/review-scope.md")),
    ("audit-plan.md", include_str!("../../prompts/audit-plan.md")),
    ("audit-judge.md", include_str!("../../prompts/audit-judge.md")),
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
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect()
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
        assert_eq!(fix.next("check", &facts).unwrap().to, Target::State("reproduce".into()));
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
        facts.put("turns", 50);
        assert_eq!(
            chat.next("work", &facts).unwrap().to,
            Target::State("wrap".into()),
            "the safety limit asks for a summary"
        );
        // Answered after a change: the check runs, once per change.
        let mut facts = Facts::default();
        facts.set("check.given");
        facts.count("edits", 1);
        assert_eq!(chat.next("work", &facts).unwrap().to, Target::State("verify".into()));
        facts.checked(false);
        assert!(matches!(chat.next("work", &facts).unwrap().to, Target::Stuck), "a failing check is not done");
        // A change only described in words is pushed back with the tools.
        let mut facts = Facts::default();
        facts.set("task.changes");
        let rule = chat.next("work", &facts).unwrap();
        assert_eq!(rule.to, Target::State("work".into()));
        assert!(rule.require_tool);
        // The fix flow keeps its ladder: a small model that keeps reading is
        // told where to edit and offered only `edit` (the bench needs it).
        let fix = Library::new(Vec::new()).flow("fix", &tools()).unwrap();
        let mut facts = Facts::default();
        facts.set("model.called_tools");
        facts.put("since_edit", 3);
        assert_eq!(fix.next("edit", &facts).unwrap().to, Target::State("target".into()));
        assert_eq!(fix.next("target", &facts).unwrap().to, Target::State("edit_only".into()));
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
        assert_eq!(state(&fix.next("check", &f).unwrap().to), "reproduce");
        let mut f = Facts::default();
        f.set("task.asked");
        f.checked(false);
        assert_eq!(state(&fix.next("reproduced", &f).unwrap().to), "gather", "an assertion fails: on to the fix");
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
        assert_eq!(state(&fix.next("reproduced", &f).unwrap().to), "gather", "two tries, then on without one");
        // An operation ends after the harness showed the tree's state.
        let chat = library.flow("chat", &tools()).unwrap();
        let mut f = Facts::default();
        f.set("task.operation");
        assert_eq!(state(&chat.next("work", &f).unwrap().to), "state");
        f.set("state.shown");
        assert_eq!(state(&chat.next("work", &f).unwrap().to), "done");
        // A review reads with its tools, then only a checked report finishes it.
        let review = library.flow("review", &tools()).unwrap();
        assert_eq!(state(&review.next("review", &Facts::default()).unwrap().to), "audit");
        let mut f = Facts::default();
        f.set("model.needs");
        assert_eq!(state(&review.next("review", &f).unwrap().to), "read", "asking for code opens the read tools");
        let mut f = Facts::default();
        f.set("model.called_tools");
        assert_eq!(state(&review.next("read", &f).unwrap().to), "read");
        f.put("turns", 30);
        assert_eq!(state(&review.next("read", &f).unwrap().to), "write", "reading is bounded, the review is not lost");
        let mut f = Facts::default();
        assert_eq!(state(&review.next("audit", &f).unwrap().to), "stuck");
        f.set("review.reported");
        assert_eq!(state(&review.next("audit", &f).unwrap().to), "done");
    }
}
