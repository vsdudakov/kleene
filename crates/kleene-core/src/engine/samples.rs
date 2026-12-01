//! Several answers to one model call, the first whose edits pass the check
//! kept (`samples = N`): small models are uneven, and the engine serves many
//! requests at once.

use super::{Engine, Run};
use crate::events::{Event, Tone};
use crate::flow::ModelStep;
use crate::model::{Reply, Request, ToolCall};
use crate::process;
use crate::tools::builtin::files::{apply_edit, apply_loosely, contained};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// One sampled answer and what it cost to get.
pub(super) struct Candidate {
    pub reply: Reply,
    pub ms: u64,
    pub ttft_ms: u64,
}

impl Engine<'_> {
    /// More answers to the request, asked at once, one per hint: a hint is
    /// a place to look first, told after the conversation, so the answers
    /// differ in where they edit (`None`: the request as it is). Order kept.
    pub(super) fn more_answers(&self, request: &Request<'_>, hints: &[Option<String>]) -> Vec<Candidate> {
        let variants: Vec<Vec<Value>> = hints
            .iter()
            .map(|hint| {
                let mut messages = request.messages.to_vec();
                if let Some(hint) = hint {
                    messages.push(serde_json::json!({"role": "user", "content": hint}));
                }
                messages
            })
            .collect();
        let (model, interrupt) = (self.model, self.interrupt);
        std::thread::scope(|scope| {
            let asks: Vec<_> = variants
                .iter()
                .map(|messages| {
                    let varied = Request { messages, ..*request };
                    scope.spawn(move || {
                        let started = std::time::Instant::now();
                        let mut first: Option<std::time::Instant> = None;
                        let reply = model.complete(&varied, interrupt, &mut |_| {
                            first.get_or_insert_with(std::time::Instant::now);
                        });
                        let ttft_ms = first.map_or(0, |t| t.duration_since(started).as_millis() as u64);
                        reply.ok().map(|reply| Candidate { reply, ms: started.elapsed().as_millis() as u64, ttft_ms })
                    })
                })
                .collect();
            asks.into_iter().filter_map(|a| a.join().ok().flatten()).collect()
        })
    }

    /// The first answer whose edits apply and make the check pass, each
    /// tried in a copy of the project of its own, never in the project: an
    /// answer is tried only when the gate would let every one of its edits
    /// through without asking (mode, rules, a unit's files, protected
    /// files), so nothing the person would have to allow is written or
    /// checked before they do. The kept answer's edits then go through the
    /// gate like any call. `None` when none passes, or there is no check or
    /// no scratch directory.
    pub(super) fn passing(&mut self, replies: &[Reply], step: &ModelStep, run: &mut Run<'_>) -> Option<usize> {
        let check = run.check.clone()?;
        let scratch = self.config.scratch_dir.clone()?;
        // The answers worth trying: edits the gate allows silently, each
        // patch once (identical answers are tried once).
        let mut tried: Vec<(usize, Vec<Value>)> = Vec::new();
        for (i, reply) in replies.iter().enumerate() {
            let calls: Vec<&ToolCall> = reply.tool_calls.iter().filter(|c| c.name == "edit").collect();
            if calls.is_empty() || !calls.iter().all(|c| self.quietly_allowed(c, step, run)) {
                continue;
            }
            let edits: Vec<Value> = calls.iter().map(|c| c.args()).collect();
            if !tried.iter().any(|(_, e)| *e == edits) {
                tried.push((i, edits));
            }
        }
        // Checked side by side, each in its own copy, a few at a time.
        let (root, timeout) = (self.config.root.clone(), self.config.limits.check_timeout);
        let interrupt = self.interrupt.clone();
        let mut results: Vec<(usize, bool, u64)> = Vec::new();
        for chunk in tried.chunks(CHECKS_AT_ONCE) {
            let done: Vec<(usize, bool, u64)> = std::thread::scope(|scope| {
                let jobs: Vec<_> = chunk
                    .iter()
                    .map(|(i, edits)| {
                        let copy = scratch.join(format!("{}-{i}", run.id));
                        let (root, check, interrupt) = (&root, &check, &interrupt);
                        scope.spawn(move || {
                            let started = std::time::Instant::now();
                            let passes = copy_project(root, &copy).is_ok()
                                && try_edits(&copy, edits).is_some()
                                && process::run(process::shell(check, &copy), timeout, interrupt)
                                    .is_ok_and(|o| o.success());
                            let _ = fs::remove_dir_all(&copy);
                            (*i, passes, started.elapsed().as_millis() as u64)
                        })
                    })
                    .collect();
                jobs.into_iter().filter_map(|j| j.join().ok()).collect()
            });
            results.extend(done);
        }
        let _ = fs::remove_dir(&scratch);
        let kept = results.iter().filter(|(_, passes, _)| *passes).map(|(i, _, _)| *i).min();
        run.log.record(
            "candidates_checked",
            &serde_json::json!({
                "answers": replies.len(),
                "tried": results.iter().map(|(i, passes, ms)| serde_json::json!({"answer": i, "passes": passes, "ms": ms})).collect::<Vec<_>>(),
                "kept": kept,
            }),
        );
        if let Some(i) = kept {
            let text = format!("Answer {} of {} passes the check; it is kept.", i + 1, replies.len());
            self.emit(run, Event::Note { tone: Tone::Info, text });
        }
        kept
    }
}

/// Sampled answers checked at once, each in its own copy.
const CHECKS_AT_ONCE: usize = 4;

/// Build and dependency folders a copy links to instead of copying.
const LINKED: &[&str] = &["target", "node_modules", ".venv", "venv"];

/// The project's files (tracked and untracked, not ignored; every file
/// outside `.git` where it is no git repository) copied to `to`, with the
/// build and dependency folders linked.
pub(super) fn copy_project(root: &Path, to: &Path) -> std::io::Result<()> {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to)?;
    let listed = process::run(
        process::program("git", &["ls-files", "-co", "--exclude-standard", "-z"], root),
        std::time::Duration::from_secs(30),
        &crate::interrupt::Interrupt::default(),
    );
    let files: Vec<String> = match listed {
        Ok(out) if out.success() => out.text.split('\0').filter(|f| !f.is_empty()).map(String::from).collect(),
        _ => walk(root, root),
    };
    for file in files {
        let (from, dest) = (root.join(&file), to.join(&file));
        if !from.is_file() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&from, &dest)?;
        // `fs::copy` may keep the source's time (a clone on macOS); a build
        // cache shared with other copies would then take the copy as built.
        if let Ok(file) = fs::File::options().write(true).open(&dest) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
    }
    #[cfg(unix)]
    for name in LINKED {
        let from = root.join(name);
        if from.is_dir() && !to.join(name).exists() {
            std::os::unix::fs::symlink(&from, to.join(name))?;
        }
    }
    Ok(())
}

pub(super) fn walk(root: &Path, dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if name != ".git" && name != ".kleene" && !LINKED.contains(&name.as_str()) {
                files.extend(walk(root, &path));
            }
        } else if let Ok(relative) = path.strip_prefix(root) {
            files.push(relative.to_string_lossy().to_string());
        }
    }
    files
}

/// Where each extra answer is told to look first: the source files the run
/// has seen and those the task's words point to, tests left out, one each
/// in turn; `None` for an answer when there are fewer places than answers.
pub(super) fn hints(seen: &[String], located: &[String], n: usize) -> Vec<Option<String>> {
    let mut places: Vec<&String> = Vec::new();
    for p in seen.iter().rev().chain(located) {
        if !p.contains("test") && !places.contains(&p) {
            places.push(p);
        }
    }
    // Different hypotheses, not only different places: each extra answer
    // gets another way the last edit could have gone wrong, then a place.
    (0..n)
        .map(|i| {
            let strategy = STRATEGIES[i % STRATEGIES.len()];
            Some(match places.get(i) {
                Some(p) => format!("{strategy} Look first at `{p}`."),
                None => strategy.to_string(),
            })
        })
        .collect()
}

/// Ways the last edit could have been wrong, one per extra answer.
const STRATEGIES: &[&str] = &[
    "Suppose the cause is not where you edited: it may be in what calls that code or in what it calls.",
    "Suppose your change was right but not enough: another place needs the same kind of change.",
    "Suppose you misread what is expected: re-read the failing assertion and the rule that produces the expected value.",
];

/// Applies the edits straight to the files; the files as they were, or
/// `None` (with nothing left changed) when one does not apply.
fn try_edits(root: &Path, edits: &[Value]) -> Option<BTreeMap<String, String>> {
    let mut before: BTreeMap<String, String> = BTreeMap::new();
    for args in edits {
        let Ok((path, full)) = contained(root, args["path"].as_str().unwrap_or_default()) else {
            restore(root, &before);
            return None;
        };
        let text = fs::read_to_string(&full).ok();
        let applied = text.as_deref().and_then(|t| {
            let (old, new) = (args["old"].as_str()?, args["new"].as_str()?);
            apply_edit(t, old, new).ok().or_else(|| apply_loosely(t, old, new))
        });
        let (Some(text), Some(applied)) = (text, applied) else {
            restore(root, &before);
            return None;
        };
        before.entry(path).or_insert(text);
        if fs::write(&full, applied.text).is_err() {
            restore(root, &before);
            return None;
        }
    }
    Some(before)
}

fn restore(root: &Path, before: &BTreeMap<String, String>) {
    for (path, text) in before {
        let _ = fs::write(root.join(path), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edits_are_tried_and_put_back() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a.rs"), "one two").unwrap();
        let before = try_edits(
            tmp.path(),
            &[json!({"path": "a.rs", "old": "one", "new": "1"}), json!({"path": "a.rs", "old": "two", "new": "2"})],
        )
        .unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("a.rs")).unwrap(), "1 2");
        restore(tmp.path(), &before);
        assert_eq!(fs::read_to_string(tmp.path().join("a.rs")).unwrap(), "one two");
        assert!(
            try_edits(
                tmp.path(),
                &[
                    json!({"path": "a.rs", "old": "one", "new": "1"}),
                    json!({"path": "a.rs", "old": "nope", "new": "x"})
                ]
            )
            .is_none()
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("a.rs")).unwrap(),
            "one two",
            "a failed try leaves nothing changed"
        );
    }

    #[test]
    fn each_extra_answer_is_sent_to_another_place() {
        let seen = vec!["tests/a_test.py".to_string(), "src/a.py".to_string(), "src/b.py".to_string()];
        let hints = hints(&seen, &["src/c.py".into(), "src/a.py".into()], 4);
        assert!(hints[0].as_deref().unwrap().contains("`src/b.py`") && hints[0].as_deref().unwrap().contains("calls"));
        assert!(
            hints[1].as_deref().unwrap().contains("`src/a.py`")
                && hints[1].as_deref().unwrap().contains("another place")
        );
        assert!(
            hints[2].as_deref().unwrap().contains("`src/c.py`") && hints[2].as_deref().unwrap().contains("assertion")
        );
        assert!(hints[3].as_deref().is_some_and(|h| !h.contains('`')), "a hypothesis without a place");
    }

    #[test]
    fn a_copy_holds_the_files_and_links_the_build_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("p");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join("src/a.rs"), "one").unwrap();
        let copy = tmp.path().join("copy");
        copy_project(&root, &copy).unwrap();
        assert_eq!(fs::read_to_string(copy.join("src/a.rs")).unwrap(), "one");
        assert!(fs::symlink_metadata(copy.join("target")).unwrap().file_type().is_symlink());
        try_edits(&copy, &[json!({"path": "src/a.rs", "old": "one", "new": "1"})]).unwrap();
        assert_eq!(fs::read_to_string(root.join("src/a.rs")).unwrap(), "one", "the project is untouched");
    }

    #[test]
    fn a_sampled_edit_never_reaches_outside_its_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let copy = tmp.path().join("copy");
        fs::create_dir_all(copy.join("src")).unwrap();
        fs::write(tmp.path().join("outside.txt"), "one").unwrap();
        let outside = tmp.path().join("outside.txt").to_string_lossy().to_string();
        for path in [outside.as_str(), "../outside.txt", "src/../../outside.txt"] {
            assert!(try_edits(&copy, &[json!({"path": path, "old": "one", "new": "1"})]).is_none(), "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path(), copy.join("link")).unwrap();
            assert!(try_edits(&copy, &[json!({"path": "link/outside.txt", "old": "one", "new": "1"})]).is_none());
        }
        assert_eq!(fs::read_to_string(tmp.path().join("outside.txt")).unwrap(), "one");
    }

    #[test]
    fn a_file_changed_in_a_copy_at_a_reused_path_is_rebuilt() {
        let has_cargo = std::process::Command::new("cargo").arg("--version").output().is_ok_and(|o| o.status.success());
        if !has_cargo {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let (one, two, copy, target) =
            (tmp.path().join("one"), tmp.path().join("two"), tmp.path().join("copy"), tmp.path().join("target"));
        for (dir, word) in [(&one, "first"), (&two, "second")] {
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(dir.join("Cargo.toml"), "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
                .unwrap();
            fs::write(dir.join("src/main.rs"), format!("fn main() {{ println!(\"{word}\"); }}\n")).unwrap();
        }
        // The second version is older on disk than the first build will be.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(two.join("src/main.rs")).unwrap().set_modified(old).unwrap();
        let run = |dir: &Path| {
            let out = std::process::Command::new("cargo")
                .args(["run", "-q"])
                .current_dir(dir)
                .env("CARGO_TARGET_DIR", &target)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        copy_project(&one, &copy).unwrap();
        assert_eq!(run(&copy), "first");
        copy_project(&two, &copy).unwrap();
        assert_eq!(run(&copy), "second", "the copy's change is built, whatever the source's time");
    }
}
