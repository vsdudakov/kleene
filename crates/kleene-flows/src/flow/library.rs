//! Where flows and prompt fragments come from. The ones compiled into the binary are templates: at a person's
//! first start they are written out to their own folder ([`install`]), by category, and from then on the flows
//! there are the flows there are: one removed is gone, one added is chosen like the rest. A project's own folder
//! comes first. Where nothing was installed (a test, a bench) the templates themselves are used.

use super::{Flow, FlowError, Known, compile};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// (category, name, text)
const BUILT_IN_FLOWS: &[(&str, &str, &str)] = &[
    ("artist", "bake", include_str!("../../flows/artist/bake.toml")),
    ("artist", "model3d", include_str!("../../flows/artist/model3d.toml")),
    ("artist", "optimize", include_str!("../../flows/artist/optimize.toml")),
    ("artist", "picture", include_str!("../../flows/artist/picture.toml")),
    ("artist", "render", include_str!("../../flows/artist/render.toml")),
    ("artist", "texture", include_str!("../../flows/artist/texture.toml")),
    ("artist", "unity", include_str!("../../flows/artist/unity.toml")),
    ("developer", "fix", include_str!("../../flows/developer/fix.toml")),
    ("developer", "implement", include_str!("../../flows/developer/implement.toml")),
    ("developer", "review", include_str!("../../flows/developer/review.toml")),
    ("developer", "self-review", include_str!("../../flows/developer/self-review.toml")),
    ("developer", "spike", include_str!("../../flows/developer/spike.toml")),
    ("general", "chat", include_str!("../../flows/general/chat.toml")),
    ("general", "aside", include_str!("../../flows/general/aside.toml")),
    ("general", "explore", include_str!("../../flows/general/explore.toml")),
    ("general", "agent", include_str!("../../flows/general/agent.toml")),
    ("services", "git", include_str!("../../flows/services/git.toml")),
    ("services", "service", include_str!("../../flows/services/service.toml")),
];

const BUILT_IN_FRAGMENTS: &[(&str, &str)] = &[
    ("task-scope.md", include_str!("../../prompts/task-scope.md")),
    ("implement.md", include_str!("../../prompts/implement.md")),
    ("review-remote.md", include_str!("../../prompts/review-remote.md")),
    ("chat.md", include_str!("../../prompts/chat.md")),
    ("fix.md", include_str!("../../prompts/fix.md")),
    ("implement-plan.md", include_str!("../../prompts/implement-plan.md")),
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

/// What was written out, and from which template: in the folder the templates were installed to.
const MANIFEST: &str = ".templates.json";
/// The folder the prompts are written out to, beside the categories.
const PROMPTS: &str = "prompts";

/// What a flow's file says of it before its states: when it is chosen.
#[derive(Deserialize, Default)]
struct Head {
    description: Option<String>,
    intent: Option<String>,
    #[serde(default)]
    builtin: bool,
}

/// A flow there is: what the one who chooses a workflow is told of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The folder it lies in (`developer`, `artist`); empty for one that lies in none.
    pub category: String,
    /// When it is chosen. A flow with none is run by name only.
    pub description: Option<String>,
    /// `read`, `change` or `operation`, where it is always one of them.
    pub intent: Option<String>,
    /// Its states are in this program, not in its file.
    pub builtin: bool,
}

impl Entry {
    /// The work its file says it always is.
    pub fn task_intent(&self) -> Option<crate::config::TaskIntent> {
        self.intent.as_deref().and_then(|i| serde_json::from_value(serde_json::json!(i)).ok())
    }
}

pub struct Library {
    dirs: Vec<PathBuf>,
    /// Workflows left out, as if no file had them: an A/B of the agent without them (ADR 0012, stage 6).
    without: Vec<String>,
    /// Each folder's record of the templates written out to it (`kleene flows reset`): a file still equal to what
    /// was written is this program's own, so this program's text is used (two versions running side by side
    /// each run their own); a file the person changed is theirs; one they removed stays removed.
    written: Vec<BTreeMap<String, String>>,
}

/// The files of `dir` and of the folders in it (the categories), with the folder each lies in.
fn files_of(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return out };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let category = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let Ok(inner) = fs::read_dir(&path) else { continue };
            let mut inner: Vec<PathBuf> = inner.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            inner.sort();
            out.extend(inner.into_iter().map(|p| (category.clone(), p)));
        } else {
            out.push((String::new(), path));
        }
    }
    out
}

/// A file's path in its folder, as the record names it: `category/file`.
fn relative(category: &str, path: &Path) -> String {
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if category.is_empty() { file } else { format!("{category}/{file}") }
}

fn entry(name: &str, category: &str, text: &str) -> Entry {
    let head: Head = toml::from_str(text).unwrap_or_default();
    Entry {
        name: name.into(),
        category: category.into(),
        description: head.description.filter(|d| !d.trim().is_empty()),
        intent: head.intent,
        builtin: head.builtin,
    }
}

impl Library {
    pub fn new(dirs: Vec<PathBuf>) -> Library {
        let written = dirs
            .iter()
            .map(|d| fs::read_to_string(d.join(MANIFEST)).ok().and_then(|t| serde_json::from_str(&t).ok()))
            .map(Option::unwrap_or_default)
            .collect();
        Library { dirs, written, without: Vec::new() }
    }

    /// What a file of folder `at` holds, as `path` there: this program's template where the file is still the
    /// one written out (none where this program has no such template), else the file's own text.
    fn own(&self, at: usize, path: &str, text: String) -> Option<String> {
        if self.written[at].get(path) != Some(&sum(text.as_bytes())) {
            return Some(text);
        }
        templates().into_iter().find(|(p, _)| p == path).map(|(_, t)| t.to_string())
    }

    /// Whether a template was written out to a folder: one not there now was removed by the person.
    fn recorded(&self, path: &str) -> bool {
        self.written.iter().any(|w| w.contains_key(path))
    }

    /// The library with the workflows `names` left out.
    #[must_use]
    pub fn without(mut self, names: &[String]) -> Library {
        self.without = names.to_vec();
        self
    }

    /// A flow by name, compiled against the tools the registry has.
    pub fn flow(&self, name: &str, tools: &[String]) -> Result<Flow, FlowError> {
        let text = self.find(&format!("{name}.toml")).ok_or_else(|| FlowError::Missing(name.into()))?;
        if entry(name, "", &text).builtin {
            return Err(FlowError::Missing(name.into()));
        }
        compile(name, &text, &Known { tools, fragment: &|f| self.fragment(f).is_some() })
    }

    pub fn fragment(&self, name: &str) -> Option<String> {
        self.find(name)
    }

    /// The flows there are: a project's, then the person's, then (where none were installed) the templates.
    pub fn catalog(&self) -> Vec<Entry> {
        let mut all: Vec<Entry> = Vec::new();
        for (at, dir) in self.dirs.iter().enumerate() {
            for (category, path) in files_of(dir) {
                let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".toml")) else {
                    continue;
                };
                if all.iter().any(|e| e.name == name) {
                    continue;
                }
                let text = fs::read_to_string(&path).ok().and_then(|t| self.own(at, &relative(&category, &path), t));
                if let Some(text) = text {
                    all.push(entry(name, &category, &text));
                }
            }
        }
        for (category, name, text) in BUILT_IN_FLOWS {
            if !all.iter().any(|e| e.name == *name) && !self.recorded(&format!("{category}/{name}.toml")) {
                all.push(entry(name, category, text));
            }
        }
        all.retain(|e| !self.without.contains(&e.name));
        all
    }

    /// The flows there are to run by their states, by name.
    pub fn flow_names(&self) -> Vec<String> {
        self.catalog().into_iter().filter(|e| !e.builtin).map(|e| e.name).collect()
    }

    /// A file by its name: in a folder or in one of its categories; a prompt falls back to the binary's own.
    fn find(&self, file: &str) -> Option<String> {
        if file.contains('/') || file.contains("..") {
            return None;
        }
        if file.strip_suffix(".toml").is_some_and(|name| self.without.iter().any(|w| w == name)) {
            return None;
        }
        // The first of the name that can be read, as the catalog shows it: one that cannot is passed over.
        let kept = self.dirs.iter().enumerate().find_map(|(at, dir)| {
            files_of(dir).into_iter().filter(|(_, path)| path.file_name().is_some_and(|n| n == file)).find_map(
                |(category, path)| {
                    fs::read_to_string(&path).ok().and_then(|t| self.own(at, &relative(&category, &path), t))
                },
            )
        });
        kept.or_else(|| match file.strip_suffix(".toml") {
            Some(name) => BUILT_IN_FLOWS
                .iter()
                .find(|(c, n, _)| *n == name && !self.recorded(&format!("{c}/{name}.toml")))
                .map(|(_, _, t)| (*t).to_string()),
            None => BUILT_IN_FRAGMENTS.iter().find(|(n, _)| *n == file).map(|(_, t)| (*t).to_string()),
        })
    }
}

fn sum(bytes: &[u8]) -> String {
    use std::fmt::Write;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// The templates, each with the path it is written out to.
fn templates() -> Vec<(String, &'static str)> {
    let flows = BUILT_IN_FLOWS.iter().map(|(category, name, text)| (format!("{category}/{name}.toml"), *text));
    flows.chain(BUILT_IN_FRAGMENTS.iter().map(|(name, text)| (format!("{PROMPTS}/{name}"), *text))).collect()
}

/// Writes the templates out to `dir`, a person's own folder of flows, as this program has them (`kleene flows
/// reset`), and records what it wrote: a file left as written stays this program's own (each version runs its
/// own text), one the person changes is theirs. Nothing writes there otherwise: kleene running does not.
///
/// # Errors
/// The folder cannot be written. What was written before the failure is still recorded.
pub fn install(dir: &Path) -> Result<(), String> {
    install_from(dir, &templates())
}

fn install_from(dir: &Path, templates: &[(String, &str)]) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let mut written = BTreeMap::new();
    let mut failure = None;
    for (path, text) in templates {
        let file = dir.join(path);
        let made = file.parent().map_or(Ok(()), |parent| fs::create_dir_all(parent).map_err(|e| failed(parent, e)));
        if let Err(why) = made.and_then(|()| fs::write(&file, text).map_err(|e| failed(&file, e))) {
            failure = Some(why);
            break;
        }
        written.insert(path.clone(), sum(text.as_bytes()));
    }
    let manifest = dir.join(MANIFEST);
    let recorded = fs::create_dir_all(dir).map_err(|e| failed(dir, e)).and_then(|()| {
        fs::write(&manifest, serde_json::to_string_pretty(&written).unwrap_or_default())
            .map_err(|e| failed(&manifest, e))
    });
    failure.map_or(recorded, Err)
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
            "workflow",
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
    fn a_workflow_left_out_is_neither_listed_nor_run() {
        let library = Library::new(Vec::new()).without(&["review".to_string()]);
        assert!(!library.flow_names().contains(&"review".to_string()));
        assert!(library.flow("review", &[]).is_err());
        assert!(library.flow_names().contains(&"self-review".to_string()));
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
        for name in &Library::new(Vec::new()).flow_names() {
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
        for name in &Library::new(Vec::new()).flow_names() {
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

    #[test]
    fn templates_written_out_are_this_programs_own_until_the_person_changes_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("flows");
        install(&dir).unwrap();
        assert!(dir.join("developer/fix.toml").exists() && dir.join("prompts/fix.md").exists());
        let library = Library::new(vec![dir.clone()]);
        let fix = library.catalog().into_iter().find(|f| f.name == "fix").unwrap();
        assert_eq!((fix.category.as_str(), fix.intent.as_deref()), ("developer", Some("change")));
        assert!(library.catalog().iter().find(|f| f.name == "agent").unwrap().builtin);
        assert!(library.flow("fix", &tools()).is_ok() && library.flow("agent", &tools()).is_err());

        // Another version wrote these and recorded them: left as written, they are this program's own.
        let spike = dir.join("developer/spike.toml");
        let mut written: BTreeMap<String, String> =
            serde_json::from_str(&fs::read_to_string(dir.join(MANIFEST)).unwrap()).unwrap();
        fs::write(&spike, "another version's text").unwrap();
        written.insert("developer/spike.toml".into(), sum(b"another version's text"));
        fs::write(dir.join("prompts/fix.md"), "another version's prompt").unwrap();
        written.insert("prompts/fix.md".into(), sum(b"another version's prompt"));
        fs::write(dir.join(MANIFEST), serde_json::to_string(&written).unwrap()).unwrap();
        let library = Library::new(vec![dir.clone()]);
        assert_eq!(library.find("spike.toml").as_deref(), Some(include_str!("../../flows/developer/spike.toml")));
        assert_eq!(library.fragment("fix.md").as_deref(), Some(include_str!("../../prompts/fix.md")));

        // Changed, it is the person's; removed, it stays removed; added, it is there in its category.
        let review = dir.join("developer/review.toml");
        let theirs = fs::read_to_string(&review).unwrap().replace("name = \"review\"", "name = \"review\"\n# mine");
        fs::write(&review, &theirs).unwrap();
        fs::remove_file(dir.join("artist/unity.toml")).unwrap();
        fs::create_dir_all(dir.join("writer")).unwrap();
        let letter = include_str!("../../flows/general/chat.toml").replace("name = \"chat\"", "name = \"letter\"");
        fs::write(dir.join("writer/letter.toml"), letter).unwrap();
        let library = Library::new(vec![dir.clone()]);
        assert_eq!(library.find("review.toml"), Some(theirs));
        assert!(matches!(library.flow("unity", &tools()), Err(FlowError::Missing(_))), "no template stands in for it");
        assert!(library.catalog().iter().any(|f| f.name == "letter" && f.category == "writer"));

        // Reset puts every template back as this program has it.
        install(&dir).unwrap();
        assert_eq!(fs::read_to_string(&spike).unwrap(), include_str!("../../flows/developer/spike.toml"));
        assert!(dir.join("artist/unity.toml").exists());
    }

    #[test]
    fn with_nothing_written_out_the_templates_are_the_workflows() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::new(vec![tmp.path().join("flows")]);
        assert!(library.flow("fix", &tools()).is_ok() && library.catalog().iter().any(|f| f.name == "unity"));
        assert!(!tmp.path().join("flows").exists(), "reading writes nothing");
    }

    #[test]
    fn a_flow_the_catalog_shows_is_found_by_name_past_one_that_cannot_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        for category in ["a", "b"] {
            fs::create_dir_all(tmp.path().join(category)).unwrap();
        }
        fs::write(tmp.path().join("a/custom.toml"), [0xFF, 0xFE, 0x00]).unwrap();
        let text = "name = \"custom\"\ndescription = \"mine\"\nsystem = \"fix.md\"\nstart = \"s\"\n[states.s]\nstep = \"harness:check\"\n[[rules]]\nfrom = \"s\"\nto = \"done\"\n";
        fs::write(tmp.path().join("b/custom.toml"), text).unwrap();
        let library = Library::new(vec![tmp.path().to_path_buf()]);
        let shown = library.catalog().into_iter().find(|e| e.name == "custom").unwrap();
        assert_eq!((shown.category.as_str(), shown.description.as_deref()), ("b", Some("mine")));
        assert_eq!(library.flow("custom", &tools()).unwrap().name, "custom");
    }
}
