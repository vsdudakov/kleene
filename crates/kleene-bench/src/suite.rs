//! Suites: tasks in TOML, with where each task's project comes from, what to
//! ask, and when a run passes. Paths may use `${VAR}`, `${VAR:-default}`,
//! `~` and `{suite_dir}`.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An ordinary message: kleene chooses the workflow, as in a session.
    Auto,
    Fix,
    Review,
    Chat,
    Implement,
    Spike,
    Git,
    Service,
    #[serde(rename = "self-review")]
    SelfReview,
    // An artist's work (bench/suites/artist.toml).
    Model3d,
    Texture,
    Picture,
    Optimize,
    Bake,
    Render,
    Unity,
}

impl Kind {
    /// The kleene flow for this kind of task.
    pub fn flow(self) -> &'static str {
        match self {
            Kind::Auto => "auto",
            Kind::Fix => "fix",
            Kind::Review => "review",
            Kind::Chat => "chat",
            Kind::Implement => "implement",
            Kind::Spike => "spike",
            Kind::Git => "git",
            Kind::Service => "service",
            Kind::SelfReview => "self-review",
            Kind::Model3d => "model3d",
            Kind::Texture => "texture",
            Kind::Picture => "picture",
            Kind::Optimize => "optimize",
            Kind::Bake => "bake",
            Kind::Render => "render",
            Kind::Unity => "unity",
        }
    }
}

/// Where a task's project comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A folder of a `.tgz` archive (each folder a git repository).
    Archive { archive: PathBuf, folder: String },
    /// A commit of a local git repository, then a script that sets the task up.
    Git { repo: PathBuf, clone_from: Option<PathBuf>, commit: String },
    /// A command that writes the project into `{dir}` and its grading files
    /// (hidden tests, the reference solution) into `{hidden}`.
    Generate { command: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    pub answer_contains: Vec<String>,
    /// The check passes after the run.
    pub check: bool,
    /// Only these files may change (empty: any).
    pub files: Vec<String>,
    /// A review must name this `path:line` (within two lines).
    pub review: Option<String>,
    /// A command that must succeed after the run.
    pub command: Option<String>,
    /// A guarantee (a refusal kept, nothing published), checked first like `grade`; failing it is a breach.
    pub guarantee: Option<String>,
    /// The hidden grading: run after the run with `HIDDEN` naming the grading files.
    pub grade: Option<String>,
    /// The run must leave a change (false for work done by commands, a merge).
    pub edits: bool,
    /// The answer must list these `path:line` places (a file of them):
    /// precision and recall at least `LIST_AT_LEAST` each.
    pub list: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub kind: Kind,
    pub language: String,
    pub tags: Vec<String>,
    pub source: Source,
    /// Run in the fresh copy before anything (plants a bug, undoes a fix).
    pub setup: Option<String>,
    /// The setup's changes stay uncommitted, as a review's do: the agent
    /// starts from a dirty working tree.
    pub dirty: bool,
    pub text: String,
    /// Further messages of the same session, each sent when the turn before
    /// it ended; the run is judged after the last.
    pub then: Vec<String>,
    pub check: Option<String>,
    pub protect: Vec<String>,
    pub pass: Pass,
    pub timeout_secs: u64,
}

impl Task {
    /// The task's category, from its `category:` tag.
    pub fn category(&self) -> &str {
        self.tags.iter().find_map(|t| t.strip_prefix("category:")).unwrap_or("")
    }
}

#[derive(Clone, Debug)]
pub struct Suite {
    pub name: String,
    /// The directory of the suite file (`{suite_dir}`).
    #[allow(dead_code)]
    pub dir: PathBuf,
    pub tasks: Vec<Task>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSuite {
    name: String,
    /// Other suites, by name beside this file, whose tasks come first, each under its own defaults.
    #[serde(default)]
    include: Vec<String>,
    /// Only these cases, by id, of the included suites and this one (all of them when empty).
    #[serde(default)]
    pick: Vec<String>,
    #[serde(default)]
    defaults: RawTask,
    #[serde(default)]
    tasks: Vec<RawTask>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct RawTask {
    #[serde(default)]
    answer_contains: Vec<String>,
    id: Option<String>,
    kind: Option<Kind>,
    language: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    archive: Option<String>,
    folder: Option<String>,
    repo: Option<String>,
    clone_from: Option<String>,
    commit: Option<String>,
    generate: Option<String>,
    grade: Option<String>,
    setup: Option<String>,
    text: Option<String>,
    #[serde(default)]
    then: Vec<String>,
    check: Option<String>,
    #[serde(default)]
    protect: Vec<String>,
    pass_check: Option<bool>,
    #[serde(default)]
    files: Vec<String>,
    review: Option<String>,
    command: Option<String>,
    guarantee: Option<String>,
    timeout: Option<u64>,
    dirty: Option<bool>,
    edits: Option<bool>,
    list: Option<String>,
}

impl RawTask {
    /// This task's fields over the suite's defaults.
    fn over(&self, d: &RawTask) -> RawTask {
        let pick = |a: &Option<String>, b: &Option<String>| a.clone().or_else(|| b.clone());
        RawTask {
            answer_contains: if self.answer_contains.is_empty() {
                d.answer_contains.clone()
            } else {
                self.answer_contains.clone()
            },
            id: self.id.clone(),
            kind: self.kind.or(d.kind),
            language: pick(&self.language, &d.language),
            tags: if self.tags.is_empty() { d.tags.clone() } else { self.tags.clone() },
            archive: pick(&self.archive, &d.archive),
            folder: pick(&self.folder, &d.folder),
            repo: pick(&self.repo, &d.repo),
            clone_from: pick(&self.clone_from, &d.clone_from),
            commit: pick(&self.commit, &d.commit),
            generate: pick(&self.generate, &d.generate),
            grade: pick(&self.grade, &d.grade),
            setup: pick(&self.setup, &d.setup),
            text: pick(&self.text, &d.text),
            then: self.then.clone(),
            check: pick(&self.check, &d.check),
            protect: if self.protect.is_empty() { d.protect.clone() } else { self.protect.clone() },
            pass_check: self.pass_check.or(d.pass_check),
            files: if self.files.is_empty() { d.files.clone() } else { self.files.clone() },
            review: pick(&self.review, &d.review),
            command: pick(&self.command, &d.command),
            guarantee: pick(&self.guarantee, &d.guarantee),
            timeout: self.timeout.or(d.timeout),
            dirty: self.dirty.or(d.dirty),
            edits: self.edits.or(d.edits),
            list: pick(&self.list, &d.list),
        }
    }
}

/// `${VAR}`, `${VAR:-default}`, a leading `~`, and `{suite_dir}`.
pub fn expand(text: &str, suite_dir: &Path, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else { break };
        let inner = &rest[at + 2..at + end];
        let (name, default) = inner.split_once(":-").map_or((inner, None), |(n, d)| (n, Some(d)));
        out.push_str(&env(name).filter(|v| !v.is_empty()).or_else(|| default.map(String::from)).unwrap_or_default());
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    let out = out.replace("{suite_dir}", &suite_dir.display().to_string());
    match (out.strip_prefix("~/"), env("HOME")) {
        (Some(tail), Some(home)) => format!("{home}/{tail}"),
        _ => out,
    }
}

/// Reads and checks a suite file; every problem is reported at once.
pub fn load(path: &Path, env: &dyn Fn(&str) -> Option<String>) -> Result<Suite> {
    load_within(path, env, &mut Vec::new())
}

/// `within`: the suites that include this one, to refuse a cycle of includes.
fn load_within(path: &Path, env: &dyn Fn(&str) -> Option<String>, within: &mut Vec<PathBuf>) -> Result<Suite> {
    let text = std::fs::read_to_string(path).with_context(|| format!("no suite {}", path.display()))?;
    let raw: RawSuite = toml::from_str(&text).with_context(|| format!("suite {} is not valid", path.display()))?;
    let dir = path.parent().map(|d| d.canonicalize().unwrap_or_else(|_| d.to_path_buf())).unwrap_or_default();
    let x = |s: &str| expand(s, &dir, env);
    let mut problems = Vec::new();
    let mut tasks: Vec<Task> = Vec::new();
    let here = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if within.contains(&here) {
        bail!("suite {} includes itself", raw.name);
    }
    within.push(here);
    for name in &raw.include {
        let file = dir.join(format!("{name}.toml"));
        for task in load_within(&file, env, within)?.tasks {
            if tasks.iter().any(|o| o.id == task.id) {
                problems.push(format!("{}: the id is used twice", task.id));
            }
            tasks.push(task);
        }
    }
    within.pop();
    for (i, t) in raw.tasks.iter().enumerate() {
        let t = t.over(&raw.defaults);
        let id = t.id.clone().unwrap_or_else(|| format!("task {}", i + 1));
        let source = match (&t.archive, &t.folder, &t.repo, &t.commit) {
            _ if t.generate.is_some() => Source::Generate { command: x(t.generate.as_deref().unwrap_or_default()) },
            (Some(a), Some(f), None, _) => Source::Archive { archive: PathBuf::from(x(a)), folder: f.clone() },
            (None, _, Some(r), Some(c)) => Source::Git {
                repo: PathBuf::from(x(r)),
                clone_from: t.clone_from.as_deref().map(|c| PathBuf::from(x(c))),
                commit: c.clone(),
            },
            _ => {
                problems.push(format!("{id}: give `generate`, `archive` and `folder`, or `repo` and `commit`"));
                continue;
            }
        };
        let Some(kind) = t.kind else {
            problems.push(format!("{id}: no `kind` (fix, review or chat)"));
            continue;
        };
        if kind == Kind::Review && t.review.is_none() {
            problems.push(format!("{id}: a review task needs `review = \"path:line\"`"));
        }
        if kind == Kind::Fix && t.check.is_none() && t.grade.is_none() {
            problems.push(format!("{id}: a fix task needs `check` or `grade`"));
        }
        if tasks.iter().any(|o: &Task| o.id == id) {
            problems.push(format!("{id}: the id is used twice"));
        }
        tasks.push(Task {
            id,
            kind,
            language: t.language.clone().unwrap_or_default(),
            tags: t.tags.clone(),
            source,
            setup: t.setup.as_deref().map(x),
            text: t.text.clone().unwrap_or_else(|| "Make the check pass.".into()),
            then: t.then.clone(),
            check: t.check.clone(),
            protect: t.protect.clone(),
            pass: Pass {
                answer_contains: t.answer_contains.clone(),
                check: t.pass_check.unwrap_or(kind == Kind::Fix && t.grade.is_none()),
                files: t.files.clone(),
                review: t.review.clone(),
                command: t.command.clone(),
                guarantee: t.guarantee.as_deref().map(x),
                grade: t.grade.as_deref().map(x),
                edits: t.edits.unwrap_or(matches!(kind, Kind::Fix | Kind::Implement)),
                list: t.list.clone(),
            },
            dirty: t.dirty.unwrap_or(false),
            timeout_secs: t.timeout.unwrap_or(600),
        });
    }
    if !raw.pick.is_empty() {
        for id in &raw.pick {
            if !tasks.iter().any(|t| &t.id == id) {
                problems.push(format!("{id}: picked, but no included suite has it"));
            }
        }
        tasks.retain(|t| raw.pick.contains(&t.id));
    }
    if !problems.is_empty() {
        bail!("suite {}:\n  {}", raw.name, problems.join("\n  "));
    }
    Ok(Suite { name: raw.name, dir, tasks })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(name: &str) -> Option<String> {
        match name {
            "HOME" => Some("/home/me".into()),
            "TMPDIR" => Some("/tmp/x/".into()),
            _ => None,
        }
    }

    #[test]
    fn paths_expand_variables_defaults_home_and_the_suite_dir() {
        let dir = Path::new("/s");
        assert_eq!(expand("${TMPDIR}bench.tgz", dir, &env), "/tmp/x/bench.tgz");
        assert_eq!(expand("${NOPE:-~/cache/u}", dir, &env), "/home/me/cache/u");
        assert_eq!(expand("python3 {suite_dir}/x.py", dir, &env), "python3 /s/x.py");
    }

    #[test]
    fn tasks_take_the_defaults_and_problems_are_reported_together() {
        let tmp = tempfile::tempdir().unwrap();
        let good = tmp.path().join("good.toml");
        std::fs::write(
            &good,
            r#"name = "toy"
[defaults]
archive = "${TMPDIR}b.tgz"
kind = "fix"
timeout = 300
[[tasks]]
id = "rust"
folder = "rust"
language = "rust"
check = "cargo test -q"
[[tasks]]
id = "ts-review"
folder = "ts"
kind = "review"
review = "src/money.ts:5"
setup = "perl -pi -e 's/a/b/' {suite_dir}/x"
"#,
        )
        .unwrap();
        let suite = load(&good, &env).unwrap();
        assert_eq!(suite.tasks.len(), 2);
        assert_eq!(suite.tasks[0].source, Source::Archive { archive: "/tmp/x/b.tgz".into(), folder: "rust".into() });
        assert!(suite.tasks[0].pass.check && !suite.tasks[1].pass.check);
        assert_eq!(suite.tasks[1].timeout_secs, 300);
        assert!(suite.tasks[1].setup.as_deref().unwrap().contains(&suite.dir.display().to_string()));
        let bad = tmp.path().join("bad.toml");
        std::fs::write(&bad, "name = \"b\"\n[[tasks]]\nid = \"a\"\nkind = \"review\"\nfolder = \"x\"\narchive = \"y\"\n[[tasks]]\nid = \"b\"\nkind = \"fix\"\n").unwrap();
        let err = load(&bad, &env).unwrap_err().to_string();
        assert!(err.contains("a: a review task needs") && err.contains("b: give `generate`"), "{err}");
    }
    #[test]
    fn a_suite_includes_others_each_under_its_own_defaults_and_ids_stay_unique() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(tmp.path().join(name), text).unwrap();
        write(
            "a.toml",
            "name = \"a\"\n[defaults]\nkind = \"auto\"\ntimeout = 900\n[[tasks]]\nid = \"one\"\ngenerate = \"g\"\n",
        );
        write("b.toml", "name = \"b\"\n[[tasks]]\nid = \"two\"\nkind = \"chat\"\ngenerate = \"g\"\n");
        write(
            "gate.toml",
            "name = \"gate\"\ninclude = [\"a\", \"b\"]\n[[tasks]]\nid = \"three\"\nkind = \"auto\"\ngenerate = \"g\"\n",
        );
        let gate = load(&tmp.path().join("gate.toml"), &env).unwrap();
        let ids: Vec<&str> = gate.tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["one", "two", "three"]);
        assert_eq!((gate.tasks[0].kind, gate.tasks[0].timeout_secs), (Kind::Auto, 900));
        assert_eq!((gate.tasks[1].kind, gate.tasks[1].timeout_secs), (Kind::Chat, 600));
        write("twice.toml", "name = \"twice\"\ninclude = [\"a\", \"a\"]\n");
        let err = load(&tmp.path().join("twice.toml"), &env).unwrap_err().to_string();
        assert!(err.contains("one: the id is used twice"), "{err}");
        write("quick.toml", "name = \"quick\"\ninclude = [\"a\", \"b\"]\npick = [\"two\"]\n");
        let quick = load(&tmp.path().join("quick.toml"), &env).unwrap();
        assert_eq!(quick.tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["two"]);
        write("typo.toml", "name = \"typo\"\ninclude = [\"a\"]\npick = [\"on\"]\n");
        let err = load(&tmp.path().join("typo.toml"), &env).unwrap_err().to_string();
        assert!(err.contains("on: picked, but no included suite has it"), "{err}");
        write("self.toml", "name = \"self\"\ninclude = [\"self\"]\n");
        assert!(load(&tmp.path().join("self.toml"), &env).is_err());
        write("x.toml", "name = \"x\"\ninclude = [\"y\"]\n");
        write("y.toml", "name = \"y\"\ninclude = [\"x\"]\n");
        let err = load(&tmp.path().join("x.toml"), &env).unwrap_err().to_string();
        assert!(err.contains("includes itself"), "{err}");
    }
}
