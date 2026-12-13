//! The bench: a flow run on task folders, each copied fresh for every trial,
//! with the pass rate, time and model calls per task.
//!
//! A bench directory holds project folders and an optional spec (`bench.toml`).
//! Without a spec, every folder is a fix task with a detected check. A spec's
//! `[tasks.<name>]` entries are the tasks: `dir` (default: the name), `task`,
//! `check`, `protect`, `flow` (default: the bench's), `seed` (a shell command
//! run in the fresh copy first, e.g. to plant a bug for a review) and
//! `expect` (`path:line`: the run passes only if its answer names that file
//! within two lines).

use crate::agents::{AgentId, Agents, headless_answer};
use crate::config::Config;
use crate::events::{Event, Status};
use crate::interrupt::Interrupt;
use crate::process;
use crate::session::Shared;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_TASK: &str = "Make the check pass.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchTask {
    pub name: String,
    pub dir: PathBuf,
    pub task: String,
    pub check: Option<String>,
    pub protect: Vec<String>,
    pub flow: Option<String>,
    pub seed: Option<String>,
    pub expect: Option<String>,
    /// The files a right fix changes: a run passes only if it changed
    /// some of them and nothing else.
    pub files: Vec<String>,
}

#[derive(Deserialize, Default)]
struct Spec {
    #[serde(default)]
    tasks: BTreeMap<String, TaskSpec>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct TaskSpec {
    dir: Option<String>,
    task: Option<String>,
    check: Option<String>,
    #[serde(default)]
    protect: Vec<String>,
    flow: Option<String>,
    seed: Option<String>,
    expect: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

/// The tasks of a bench directory, by folder name, described by `spec`
/// (`<dir>/bench.toml` when not named).
pub fn tasks(dir: &Path, spec: Option<&Path>) -> Result<Vec<BenchTask>, String> {
    let spec_path = spec.map_or_else(|| dir.join("bench.toml"), Path::to_path_buf);
    let spec: Spec = match fs::read_to_string(&spec_path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", spec_path.display()))?,
        Err(_) if spec.is_none() => Spec::default(),
        Err(e) => return Err(format!("{}: {e}", spec_path.display())),
    };
    let names: Vec<String> = if spec.tasks.is_empty() {
        let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        entries
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect()
    } else {
        spec.tasks.keys().cloned().collect()
    };
    let spec_dir = spec_path.parent().map(|d| d.canonicalize().unwrap_or_else(|_| d.to_path_buf())).unwrap_or_default();
    let spec_dir = spec_dir.display().to_string();
    let mut out = Vec::new();
    for name in names {
        let s = spec.tasks.get(&name).cloned().unwrap_or_default();
        let folder = dir.join(s.dir.as_deref().unwrap_or(&name));
        if !folder.is_dir() {
            return Err(format!("task {name}: no folder {}", folder.display()));
        }
        out.push(BenchTask {
            dir: folder,
            task: s.task.unwrap_or_else(|| DEFAULT_TASK.into()),
            check: s.check,
            protect: s.protect,
            flow: s.flow,
            seed: s.seed.map(|seed| seed.replace("{spec_dir}", &spec_dir)),
            expect: s.expect,
            files: s.files,
            name,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Trial {
    pub task: String,
    pub attempt: usize,
    pub status: Status,
    pub seconds: f64,
    pub model_calls: u32,
    pub tokens_sent: u64,
    /// Done, and naming the expected place when the task expects one.
    pub passed: bool,
}

/// One trial: a fresh copy of the task folder under `scratch`, the flow run on it.
pub fn trial(
    task: &BenchTask,
    attempt: usize,
    flow: &str,
    base: &Config,
    scratch: &Path,
    on_event: &mut dyn FnMut(AgentId, &Event),
) -> Result<Trial, String> {
    let copy = scratch.join(format!("{}-{attempt}", task.name));
    let _ = fs::remove_dir_all(&copy);
    fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
    let cp = process::program("cp", &["-R", &task.dir.to_string_lossy(), &copy.to_string_lossy()], scratch);
    let out = process::run(cp, Duration::from_secs(300), &Interrupt::default()).map_err(|e| e.to_string())?;
    if !out.success() {
        return Err(format!("could not copy {}: {}", task.name, out.text.trim()));
    }
    if let Some(seed) = &task.seed {
        let out = process::run(process::shell(seed, &copy), Duration::from_secs(60), &Interrupt::default())
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(format!("the seed of {} failed: {}", task.name, out.text.trim()));
        }
    }
    let mut config = base.clone();
    config.root.clone_from(&copy);
    config.check.clone_from(&task.check);
    config.protect.extend(task.protect.iter().cloned());
    let mode = config.mode;
    let shared = Shared::new(&config);
    let mut agents = Agents::new(config, shared);
    let id = agents.start(task.flow.as_deref().unwrap_or(flow), &task.task, None);
    let result = agents
        .wait(id, on_event, &mut |e| headless_answer(mode, e))
        .ok_or_else(|| format!("{} ended without a result", task.name))?;
    let said = format!("{}\n{}", result.answer, result.summary);
    let found = task.expect.as_deref().is_none_or(|e| names_place(&said, e));
    let right_files = task.files.is_empty()
        || (!result.files_changed.is_empty() && result.files_changed.iter().all(|f| task.files.contains(f)));
    Ok(Trial {
        passed: result.status == Status::Done && found && right_files,
        task: task.name.clone(),
        attempt,
        status: result.status,
        seconds: result.stats.elapsed_ms as f64 / 1000.0,
        model_calls: result.stats.model_calls,
        tokens_sent: result.stats.tokens_sent,
    })
}

/// Per task: trials passed, of how many, mean seconds, the model calls of each.
pub fn tally(trials: &[Trial]) -> Vec<(String, usize, usize, f64, Vec<u32>)> {
    let mut by_task: BTreeMap<&str, Vec<&Trial>> = BTreeMap::new();
    for t in trials {
        by_task.entry(&t.task).or_default().push(t);
    }
    by_task
        .into_iter()
        .map(|(name, ts)| {
            let passed = ts.iter().filter(|t| t.passed).count();
            let mean = ts.iter().map(|t| t.seconds).sum::<f64>() / ts.len() as f64;
            (name.to_string(), passed, ts.len(), mean, ts.iter().map(|t| t.model_calls).collect())
        })
        .collect()
}

/// Whether `answer` names `expect` (`path:line`) within two lines.
pub fn names_place(answer: &str, expect: &str) -> bool {
    let Some((path, line)) = expect.rsplit_once(':') else { return answer.contains(expect) };
    let Ok(line) = line.parse::<i64>() else { return false };
    let Ok(pattern) = regex::Regex::new(&format!(r"{}:(\d+)", regex::escape(path))) else { return false };
    pattern.captures_iter(answer).any(|c| c[1].parse::<i64>().is_ok_and(|n| (n - line).abs() <= 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_come_from_folders_and_the_spec() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("rust")).unwrap();
        fs::create_dir(tmp.path().join("ts")).unwrap();
        assert_eq!(tasks(tmp.path(), None).unwrap().len(), 2, "without a spec every folder is a task");
        let spec = "[tasks.rust]\n[tasks.ts]\ncheck = \"npx tsc\"\nprotect = [\"src/check.ts\"]\n";
        fs::write(tmp.path().join("bench.toml"), spec).unwrap();
        let found = tasks(tmp.path(), None).unwrap();
        assert!(tasks(tmp.path(), Some(&tmp.path().join("missing.toml"))).is_err());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "rust");
        assert_eq!(found[0].check, None);
        assert_eq!(found[1].check.as_deref(), Some("npx tsc"));
        assert_eq!(found[1].protect, ["src/check.ts"]);
        assert_eq!(found[1].task, DEFAULT_TASK);
    }

    #[test]
    fn a_review_passes_when_it_names_the_place() {
        assert!(names_place("**bug** `src/cart.rs:7` — drops a line", "src/cart.rs:7"));
        assert!(names_place("see src/cart.rs:8", "src/cart.rs:7"));
        assert!(!names_place("see src/cart.rs:12", "src/cart.rs:7"));
        assert!(!names_place("see src/pricing.rs:7", "src/cart.rs:7"));
    }

    #[test]
    fn a_spec_names_its_tasks_and_their_folders() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("rust")).unwrap();
        let spec = tmp.path().join("review.toml");
        fs::write(
            &spec,
            "[tasks.skip]\ndir = \"rust\"\nflow = \"review\"\nseed = \"true\"\nexpect = \"src/cart.rs:7\"\n",
        )
        .unwrap();
        let found = tasks(tmp.path(), Some(&spec)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "skip");
        assert!(found[0].dir.ends_with("rust"));
        assert_eq!(found[0].flow.as_deref(), Some("review"));
        fs::write(&spec, "[tasks.nope]\n").unwrap();
        assert!(tasks(tmp.path(), Some(&spec)).is_err());
    }

    #[test]
    fn the_tally_counts_passes_per_task() {
        let t = |task: &str, status, seconds| Trial {
            task: task.into(),
            attempt: 0,
            status,
            seconds,
            model_calls: 1,
            tokens_sent: 0,
            passed: status == Status::Done,
        };
        let rows = tally(&[t("a", Status::Done, 2.0), t("a", Status::Stuck, 4.0), t("b", Status::Done, 1.0)]);
        assert_eq!(rows[0], ("a".into(), 1, 2, 3.0, vec![1, 1]));
        assert_eq!(rows[1].1, 1);
    }
}
