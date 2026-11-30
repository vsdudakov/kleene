//! The bench: a flow run on task folders, each copied fresh for every trial,
//! with the pass rate, time and model calls per task.
//!
//! A bench directory holds one folder per task and an optional `bench.toml`:
//! `[tasks.<folder>]` with `task`, `check` and `protect`; a folder without an
//! entry gets the default task and a detected check.

use crate::config::Config;
use crate::engine::Io;
use crate::events::Status;
use crate::interrupt::Interrupt;
use crate::process;
use crate::session::Session;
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
}

#[derive(Deserialize, Default)]
struct Spec {
    #[serde(default)]
    tasks: BTreeMap<String, TaskSpec>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct TaskSpec {
    task: Option<String>,
    check: Option<String>,
    #[serde(default)]
    protect: Vec<String>,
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
    let mut out = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in entries.flatten().filter(|e| e.path().is_dir()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let s = spec.tasks.get(&name).cloned().unwrap_or_default();
        out.push(BenchTask {
            dir: e.path(),
            task: s.task.unwrap_or_else(|| DEFAULT_TASK.into()),
            check: s.check,
            protect: s.protect,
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
}

/// One trial: a fresh copy of the task folder under `scratch`, the flow run on it.
pub fn trial(
    task: &BenchTask,
    attempt: usize,
    flow: &str,
    base: &Config,
    scratch: &Path,
    io: &mut dyn Io,
) -> Result<Trial, String> {
    let copy = scratch.join(format!("{}-{attempt}", task.name));
    let _ = fs::remove_dir_all(&copy);
    fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
    let cp = process::program("cp", &["-R", &task.dir.to_string_lossy(), &copy.to_string_lossy()], scratch);
    let out = process::run(cp, Duration::from_secs(300), &Interrupt::default()).map_err(|e| e.to_string())?;
    if !out.success() {
        return Err(format!("could not copy {}: {}", task.name, out.text.trim()));
    }
    let mut config = base.clone();
    config.root.clone_from(&copy);
    config.check.clone_from(&task.check);
    config.protect.extend(task.protect.iter().cloned());
    let mut session = Session::new(config, Vec::new());
    let result = session.run(flow, &task.task, io, &Interrupt::default());
    Ok(Trial {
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
            let passed = ts.iter().filter(|t| t.status == Status::Done).count();
            let mean = ts.iter().map(|t| t.seconds).sum::<f64>() / ts.len() as f64;
            (name.to_string(), passed, ts.len(), mean, ts.iter().map(|t| t.model_calls).collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_come_from_folders_and_the_spec() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("rust")).unwrap();
        fs::create_dir(tmp.path().join("ts")).unwrap();
        fs::write(tmp.path().join("bench.toml"), "[tasks.ts]\ncheck = \"npx tsc\"\nprotect = [\"src/check.ts\"]\n")
            .unwrap();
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
    fn the_tally_counts_passes_per_task() {
        let t = |task: &str, status, seconds| Trial {
            task: task.into(),
            attempt: 0,
            status,
            seconds,
            model_calls: 1,
            tokens_sent: 0,
        };
        let rows = tally(&[t("a", Status::Done, 2.0), t("a", Status::Stuck, 4.0), t("b", Status::Done, 1.0)]);
        assert_eq!(rows[0], ("a".into(), 1, 2, 3.0, vec![1, 1]));
        assert_eq!(rows[1].1, 1);
    }
}
