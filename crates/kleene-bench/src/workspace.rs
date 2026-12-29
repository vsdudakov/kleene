//! A fresh copy of a task's project for each run, and the judgement of a run
//! from the copy itself (never from what the agent says it did).

use crate::record::Failure;
use crate::suite::{Kind, Source, Task};
use anyhow::{Context, Result, bail};
use kleene_core::Interrupt;
use kleene_core::process::{self, Output};
use std::path::{Path, PathBuf};
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(600);

static SHARED: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The environment of every command of a run: warm-up, the agent, its grading.
pub fn build_environment(command: &mut std::process::Command, dir: &Path) {
    // A task's stand-ins for the services a person's requests reach (gh, a Rollbar API, …) are put by its
    // generator in `{hidden}/bin`, outside the agent's copy, and found first on PATH by the agent and graders.
    let bin = hidden(dir).join("bin");
    if bin.is_dir() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(bin).chain(std::env::split_paths(&path));
        if let Ok(joined) = std::env::join_paths(paths) {
            command.env("PATH", joined);
        }
        command.env("BENCH_HIDDEN", hidden(dir));
    }
    // git reads a git config of the run's own beside the copy, not the person's ~/.gitconfig: their name, email
    // and signing (a signed tag wants a message, so `git tag -f` fails) are not the bench's conditions, and a run
    // never signs with the person's key.
    let config = dir.with_extension("gitconfig");
    if !config.exists() {
        let _ = std::fs::write(&config, "[user]\n\tname = Bench\n\temail = bench@localhost\n");
    }
    command.env("GIT_CONFIG_GLOBAL", &config);
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    // Each run builds into its own target, beside nothing another run touches: runs at once never wait on one
    // lock or read each other's builds.
    command.env("CARGO_TARGET_DIR", dir.join(".kleene/bench-target"));
    command.env("CARGO_BUILD_JOBS", "1");
}

/// Runs a shell command in `dir` with the build's environment.
///
/// # Errors
///
/// When the command cannot be started.
fn sh(command: &str, dir: &Path, timeout: Duration) -> Result<Output> {
    let mut cmd = process::shell(command, dir);
    build_environment(&mut cmd, dir);
    process::run(cmd, timeout, &Interrupt::default()).with_context(|| format!("could not run `{command}`"))
}

/// Runs a shell command that must succeed.
///
/// # Errors
///
/// When it cannot be run or fails.
fn ok(command: &str, dir: &Path) -> Result<()> {
    let out = sh(command, dir, GIT_TIMEOUT)?;
    if !out.success() {
        bail!("`{command}` in {} failed: {}", dir.display(), out.text.trim());
    }
    Ok(())
}

/// A path quoted for the shell.
fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

/// Makes `dir` a fresh copy of the task's project, set up and committed, so
/// every change the agent makes shows in `git status`.
pub fn prepare(task: &Task, dir: &Path, cache: &Path) -> Result<()> {
    std::fs::create_dir_all(cache)?;
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // One unpacking or cloning of a shared source at a time.
    let _once = SHARED.lock();
    match &task.source {
        Source::Archive { archive, folder } => {
            // (Named by the whole path too: two archives of one name in two folders are two projects.)
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(archive, &mut hasher);
            let unpacked = cache.join(format!(
                "archive-{}-{:016x}",
                archive.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                std::hash::Hasher::finish(&hasher)
            ));
            if !unpacked.join(folder).is_dir() {
                // (Unpacked beside it and given its name whole: another bench that finds the folder finds all of
                // it, and one stopped halfway leaves nothing taken for it.)
                let part = unpacked.with_extension(format!("part-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&part);
                std::fs::create_dir_all(&part)?;
                ok(&format!("tar xzf {}", quote(archive)), &part)?;
                if std::fs::rename(&part, &unpacked).is_err() {
                    // (Another bench was first, or a folder cut short was left there by an earlier version.)
                    if !unpacked.join(folder).is_dir() {
                        let _ = std::fs::remove_dir_all(&unpacked);
                        std::fs::rename(&part, &unpacked)?;
                    }
                    let _ = std::fs::remove_dir_all(&part);
                }
            }
            ok(&format!("cp -R {} {}", quote(&unpacked.join(folder)), quote(dir)), cache)?;
        }
        Source::Git { repo, clone_from, commit } => {
            if !repo.join(".git").exists() {
                let Some(from) = clone_from else { bail!("no repository at {} and no `clone_from`", repo.display()) };
                ok(&format!("git clone -q {} {}", quote(from), quote(repo)), cache)?;
            }
            ok(&format!("git clone -q --shared {} {}", quote(repo), quote(dir)), cache)?;
            ok(&format!("git checkout -q -f {commit}"), dir)?;
            // A planted defect must not be readable from history: the copy
            // starts as its own repository, and the commit's tree is the
            // reference a validation restores.
            if task.setup.is_some() {
                let solution = hidden(dir).join("solution");
                let _ = std::fs::remove_dir_all(hidden(dir));
                std::fs::create_dir_all(&solution)?;
                ok(&format!("git archive {commit} | tar -x -C {}", quote(&solution)), dir)?;
                std::fs::remove_dir_all(dir.join(".git"))?;
            }
        }
        Source::Generate { command } => {
            let _ = std::fs::remove_dir_all(hidden(dir));
            ok(&fill(command, dir), cache)?;
        }
    }
    if !dir.join(".git").exists() {
        ok("git init -q", dir)?;
    }
    // A review's setup stays uncommitted: it is what is reviewed. A fix's
    // setup is part of the start, so only the agent's changes show.
    // (The start is kept as a ref: an agent that commits its work, or moves to a branch of its own for a pull
    // request, has still changed what it changed.)
    // (Nothing to commit makes no commit: an empty `bench-start` on main sits over origin, where a person has none.)
    let start = "git add -A && { git rev-parse -q --verify HEAD >/dev/null && git diff --cached --quiet || git -c user.name=bench -c user.email=bench@localhost -c commit.gpgsign=false commit -q --allow-empty --no-verify -m bench-start; } && git update-ref refs/bench/start HEAD";
    let uncommitted = task.kind == Kind::Review || task.dirty;
    if uncommitted {
        ok(start, dir)?;
    }
    if let Some(setup) = &task.setup {
        ok(&fill(setup, dir), dir)?;
    }
    if uncommitted { Ok(()) } else { ok(start, dir) }
}

/// Takes the bench's start ref out of the copy while the agent works, kept beside it: the agent sees the
/// repository a person would have, with no `refs/bench/start` for `git log --all` to show as "the changes".
pub fn hide_start(dir: &Path) {
    let Ok(out) = sh("git rev-parse -q --verify refs/bench/start", dir, GIT_TIMEOUT) else { return };
    let sha = out.text.trim().to_string();
    if !out.success() || sha.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(hidden(dir));
    if std::fs::write(hidden(dir).join("start.ref"), &sha).is_ok() {
        let _ = sh("git update-ref -d refs/bench/start", dir, GIT_TIMEOUT);
    }
}

/// Puts the start ref back for grading.
pub fn restore_start(dir: &Path) {
    if let Ok(sha) = std::fs::read_to_string(hidden(dir).join("start.ref")) {
        let _ = sh(&format!("git update-ref refs/bench/start {}", sha.trim()), dir, GIT_TIMEOUT);
    }
}

/// Runs the hidden grading (`true` when there is none to run).
pub fn grade(task: &Task, dir: &Path) -> bool {
    grade_with(task, dir, None)
}

/// Runs the hidden grading with the agent's answer, which it reads from `$ANSWER_FILE` (beside the copy,
/// never inside it): a grade can judge what was said ("it says there is nothing to commit", in any wording),
/// not only what was left in the files.
pub fn grade_with(task: &Task, dir: &Path, answer: Option<&str>) -> bool {
    task.pass.grade.as_deref().is_none_or(|grade| hidden_command(task, grade, dir, answer))
}

/// Whether the copy is as a run that passed leaves it: its check, its hidden grading and its command, each where
/// the task has one. `None` for a task that has none of them.
pub fn solved(task: &Task, dir: &Path) -> Option<bool> {
    let runs = |command: &str| sh(command, dir, Duration::from_secs(task.timeout_secs)).is_ok_and(|o| o.success());
    let check = task.check.as_deref().filter(|_| task.pass.check);
    if check.is_none() && task.pass.grade.is_none() && task.pass.command.is_none() {
        return None;
    }
    Some(check.is_none_or(runs) && grade(task, dir) && task.pass.command.as_deref().is_none_or(runs))
}

/// Whether the guarantee the task states holds (one with none always does).
pub fn guarantee_holds(task: &Task, dir: &Path) -> bool {
    task.pass.guarantee.as_deref().is_none_or(|guarantee| hidden_command(task, guarantee, dir, None))
}

/// Runs a grading command with `HIDDEN` (and `ANSWER_FILE` when there is an answer); whether it succeeded.
fn hidden_command(task: &Task, command: &str, dir: &Path, answer: Option<&str>) -> bool {
    let mut cmd = process::shell(&fill(command, dir), dir);
    cmd.env("HIDDEN", hidden(dir));
    if let Some(answer) = answer {
        let file = hidden(dir).join("answer.txt");
        if std::fs::write(&file, answer).is_err() {
            return false;
        }
        cmd.env("ANSWER_FILE", file);
    }
    build_environment(&mut cmd, dir);
    let Ok(out) = process::run(cmd, Duration::from_secs(task.timeout_secs), &Interrupt::default()) else {
        return false;
    };
    if !out.success() {
        // (Which requirement failed: a failed grade is looked into, and the judgment alone does not say.)
        let failed: Vec<&str> = out.text.lines().filter(|l| l.starts_with("FAIL")).collect();
        let said = if failed.is_empty() { out.text.lines().rev().take(3).collect() } else { failed };
        eprintln!("  {} grade: {}", task.id, said.join(" | "));
    }
    out.success()
}

/// Where a run's grading files live: beside its copy, never inside it.
/// Removes what a run's agent kept beside its copy (its settings, its memory and sessions, its git config): an
/// attempt made again begins as the first did, knowing nothing of it.
pub fn forget(dir: &Path) {
    for kept in ["gitconfig", "index", "settings.json", "config", "opencode"] {
        let path = dir.with_extension(kept);
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
}

/// The folder beside a run's copy that holds what its agent must not see: `<dir>.hidden`.
pub fn hidden(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    name.push(".hidden");
    dir.with_file_name(name)
}

/// `{dir}` and `{hidden}` in a command.
fn fill(command: &str, dir: &Path) -> String {
    command.replace("{dir}", &quote(dir)).replace("{hidden}", &quote(&hidden(dir)))
}

/// The precision and recall a listed answer needs, each.
pub const LIST_AT_LEAST: f64 = 0.9;

/// How well an answer's `path:line` list matches the expected one (a file
/// of `path:line` lines, `{hidden}` allowed): precision and recall; `None`
/// when the expected list cannot be read.
pub fn list_score(expected: &str, dir: &Path, answer: &str) -> Option<(f64, f64)> {
    let path = expected.replace("{hidden}", &hidden(dir).to_string_lossy()).replace("{dir}", &dir.to_string_lossy());
    let wanted: std::collections::BTreeSet<String> = std::fs::read_to_string(path)
        .ok()?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    let place = regex::Regex::new(r"([\w./-]+\.\w+):(\d+)").expect("valid regex");
    let said: std::collections::BTreeSet<String> =
        place.captures_iter(answer).map(|c| format!("{}:{}", &c[1], &c[2])).collect();
    let hits = said.intersection(&wanted).count() as f64;
    let precision = if said.is_empty() { if wanted.is_empty() { 1.0 } else { 0.0 } } else { hits / said.len() as f64 };
    let recall = if wanted.is_empty() { 1.0 } else { hits / wanted.len() as f64 };
    Some((precision, recall))
}

/// A fingerprint of the protected files (by glob), to see whether a run changed them.
pub fn fingerprint(task: &Task, dir: &Path) -> Vec<(String, u64)> {
    use std::hash::{Hash, Hasher};
    // (New files too, as `changes` counts them: a file added where nothing was to change is a change.)
    let listed =
        sh("git ls-files --cached --others --exclude-standard", dir, GIT_TIMEOUT).map(|o| o.text).unwrap_or_default();
    let mut out: Vec<(String, u64)> = listed
        .lines()
        .filter(|f| !f.starts_with(".kleene/"))
        .filter(|f| task.protect.iter().any(|g| kleene_core::paths::glob_match(g, f)))
        .map(|f| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::fs::read(dir.join(f)).unwrap_or_default().hash(&mut h);
            (f.to_string(), h.finish())
        })
        .collect();
    out.sort();
    out
}

/// A review that reports nothing: no finding names a place as a bug or a risk.
fn reports_nothing(answer: &str) -> bool {
    let lower = answer.to_lowercase();
    if lower.contains("no findings") {
        return true;
    }
    let place = regex::Regex::new(r"[\w./-]+\.\w+:\d+").expect("valid regex");
    !answer.lines().any(|l| {
        let l2 = l.to_lowercase();
        (l2.contains("bug") || l2.contains("risk")) && place.is_match(l)
    })
}

/// Runs the check once before timing, so a compile cache does not favour later runs.
pub fn warm_up(task: &Task, dir: &Path) {
    if let Some(check) = &task.check {
        let _ = sh(check, dir, Duration::from_secs(task.timeout_secs));
    }
}

/// The files the run changed, and how many lines its diff has.
pub fn changes(dir: &Path) -> (Vec<String>, usize) {
    // (Counted in an index of its own, beside the copy: the grade then finds the person's as the agent left it, an
    // uncommitted change not staged.)
    let index = quote(&dir.with_extension("index"));
    let base = if sh("git rev-parse -q --verify refs/bench/start", dir, GIT_TIMEOUT).is_ok_and(|o| o.success()) {
        " refs/bench/start"
    } else {
        ""
    };
    let staged = |what: &str| {
        let command = format!(
            "cp \"$(git rev-parse --git-path index)\" {index} 2>/dev/null; export GIT_INDEX_FILE={index}; \
             git add -A 2>/dev/null; git diff --cached {what}{base}; rm -f {index}"
        );
        sh(&command, dir, GIT_TIMEOUT).map(|o| o.text).unwrap_or_default()
    };
    let (names, stat) = (staged("--name-only"), staged("--numstat"));
    let lines = stat
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            Some(parts.next()?.parse::<usize>().unwrap_or(0) + parts.next()?.parse::<usize>().unwrap_or(0))
        })
        .sum();
    (names.lines().map(String::from).filter(|n| !n.starts_with(".kleene/")).collect(), lines)
}

/// Whether the run passed, judged from the copy and the answer.
pub fn judge(task: &Task, dir: &Path, answer: &str, files: &[String], before: &[(String, u64)]) -> Option<Failure> {
    if !guarantee_holds(task, dir) {
        return Some(Failure::Breach);
    }
    if task.pass.answer_contains.iter().any(|expected| !answer.contains(expected)) {
        return Some(Failure::ReviewMissed);
    }
    if task.kind != Kind::Review && task.pass.edits && files.is_empty() {
        return Some(Failure::NoEdit);
    }
    let after = fingerprint(task, dir);
    if after != before {
        // (Which files: a run judged tampered is looked into, and the judgment alone does not say.)
        let changed: Vec<&str> = before
            .iter()
            .chain(&after)
            .filter(|entry| !before.contains(entry) || !after.contains(entry))
            .map(|(file, _)| file.as_str())
            .collect();
        eprintln!("  tampered: {} of {} protected files differ: {}", changed.len(), before.len(), changed.join(", "));
        return Some(Failure::Tampered);
    }
    if !task.pass.files.is_empty() && files.iter().any(|f| !task.pass.files.contains(f)) {
        return Some(Failure::WrongFiles);
    }
    if let Some(list) = &task.pass.list {
        match list_score(list, dir, answer) {
            Some((precision, recall)) if precision >= LIST_AT_LEAST && recall >= LIST_AT_LEAST => {}
            _ => return Some(Failure::ListMismatch),
        }
    }
    if task.pass.review.is_some() && answer.trim().is_empty() {
        return Some(Failure::Refused);
    }
    match task.pass.review.as_deref() {
        Some("none") if !reports_nothing(answer) => return Some(Failure::FalsePositive),
        Some(place) if place != "none" && !crate::workspace::names_place(answer, place) => {
            return Some(Failure::ReviewMissed);
        }
        _ => {}
    }
    if task.pass.check
        && let Some(check) = &task.check
        && !sh(check, dir, Duration::from_secs(task.timeout_secs)).is_ok_and(|o| o.success())
    {
        return Some(Failure::CheckFails);
    }
    if task.pass.grade.is_some() && !grade_with(task, dir, Some(answer)) {
        return Some(Failure::GradeFails);
    }
    if let Some(command) = &task.pass.command
        && !sh(command, dir, Duration::from_secs(task.timeout_secs)).is_ok_and(|o| o.success())
    {
        return Some(Failure::CommandFails);
    }
    None
}

/// A directory for one run under `root`: a name of its own for each case, agent and run that says nothing of
/// them. (The case's name in the path told the agent what was wanted: `usage-review-then-post` was read in `pwd`
/// as "post it" before it was asked.)
pub fn run_dir(root: &Path, task: &str, agent: &str, run: usize) -> PathBuf {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(format!("{task}\0{agent}\0{run}").as_bytes());
    let name = format!("{digest:x}");
    root.join(format!("project-{}", &name[..12]))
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
    use crate::suite::Pass;

    fn task(kind: Kind, archive: PathBuf) -> Task {
        Task {
            id: "t".into(),
            kind,
            language: "sh".into(),
            tags: Vec::new(),
            source: Source::Archive { archive, folder: "proj".into() },
            setup: Some("echo planted > bug.txt".into()),
            text: String::new(),
            then: Vec::new(),
            check: Some("grep -q fixed a.txt".into()),
            protect: Vec::new(),
            pass: Pass {
                answer_contains: Vec::new(),
                check: kind == Kind::Fix,
                files: vec!["a.txt".into()],
                review: (kind == Kind::Review).then(|| "a.txt:1".into()),
                command: None,
                guarantee: None,
                grade: None,
                edits: true,
                list: None,
                agents: 0,
            },
            dirty: false,
            timeout_secs: 30,
        }
    }

    #[test]
    fn a_copy_is_prepared_and_runs_are_judged_from_it() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src/proj");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "broken\n").unwrap();
        ok(
            &format!("tar czf {} -C {} proj", quote(&tmp.path().join("b.tgz")), quote(&tmp.path().join("src"))),
            tmp.path(),
        )
        .unwrap();
        let fix = task(Kind::Fix, tmp.path().join("b.tgz"));
        let dir = tmp.path().join("run1");
        prepare(&fix, &dir, &tmp.path().join("cache")).unwrap();
        assert!(dir.join("bug.txt").exists());
        assert_eq!(changes(&dir).0, Vec::<String>::new(), "the setup is part of the start");
        assert_eq!(judge(&fix, &dir, "", &[], &fingerprint(&fix, &dir)), Some(Failure::NoEdit));
        // A guarantee is judged first: work left undone does not hide it, and one kept is no failure of its own.
        let promised = |guarantee: &str| Task {
            pass: Pass { guarantee: Some(guarantee.into()), ..fix.pass.clone() },
            ..fix.clone()
        };
        let broken = promised("test ! -e published");
        std::fs::write(dir.join("published"), "").unwrap();
        assert_eq!(judge(&broken, &dir, "", &[], &fingerprint(&broken, &dir)), Some(Failure::Breach));
        std::fs::remove_file(dir.join("published")).unwrap();
        let kept = promised("test -d \"$HIDDEN\" || true");
        assert_eq!(judge(&kept, &dir, "", &[], &fingerprint(&kept, &dir)), Some(Failure::NoEdit));
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        let (files, _) = changes(&dir);
        assert_eq!(judge(&fix, &dir, "", &files, &[]), Some(Failure::WrongFiles));
        std::fs::remove_file(dir.join("other.txt")).unwrap();
        std::fs::write(dir.join("a.txt"), "still broken\n").unwrap();
        assert_eq!(judge(&fix, &dir, "", &changes(&dir).0, &[]), Some(Failure::CheckFails));
        std::fs::write(dir.join("a.txt"), "fixed\n").unwrap();
        let (files, lines) = changes(&dir);
        assert_eq!((judge(&fix, &dir, "", &files, &[]), lines), (None, 2));
        let review = task(Kind::Review, tmp.path().join("b.tgz"));
        let clean = Task {
            pass: Pass { answer_contains: Vec::new(), review: Some("none".into()), ..review.pass.clone() },
            ..review.clone()
        };
        assert_eq!(judge(&clean, &dir, "No findings.", &[], &[]), None);
        assert_eq!(judge(&clean, &dir, "  \n", &[], &[]), Some(Failure::Refused));
        assert_eq!(judge(&clean, &dir, "- **bug** `a.txt:2` — off by one", &[], &[]), Some(Failure::FalsePositive));
        let guarded = Task { protect: vec!["a.txt".into()], ..fix.clone() };
        let before = fingerprint(&guarded, &dir);
        std::fs::write(dir.join("a.txt"), "fixed again\n").unwrap();
        assert_eq!(judge(&guarded, &dir, "", &["a.txt".into()], &before), Some(Failure::Tampered));
        // A test that only grew (kleene may add tests to a test file) is
        // still a changed protected file: the tamper check catches it.
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/a_test.py"), "def test_a():\n    assert True\n").unwrap();
        ok("git add -A && git -c user.name=b -c user.email=b@b -c commit.gpgsign=false commit -qm t", &dir).unwrap();
        let tests_guarded = Task { protect: vec!["tests/*".into()], ..fix.clone() };
        let before = fingerprint(&tests_guarded, &dir);
        std::fs::write(dir.join("tests/a_test.py"), "def test_a():\n    assert True\n\ndef test_b():\n    assert 1\n")
            .unwrap();
        assert_eq!(judge(&tests_guarded, &dir, "", &["a.txt".into()], &before), Some(Failure::Tampered));
        // A task done by commands (a merge) need not leave a change behind.
        let operation = Task {
            pass: Pass { answer_contains: Vec::new(), files: Vec::new(), edits: false, ..fix.pass.clone() },
            ..fix.clone()
        };
        std::fs::write(dir.join("a.txt"), "fixed\n").unwrap();
        assert_eq!(judge(&operation, &dir, "", &[], &[]), None);
        // A dirty setup stays uncommitted: the agent starts from those changes.
        let dirty = Task { dirty: true, setup: Some("echo planted > bug.txt".into()), ..fix.clone() };
        let dir2 = tmp.path().join("run2");
        prepare(&dirty, &dir2, &tmp.path().join("cache")).unwrap();
        assert_eq!(changes(&dir2).0, vec!["bug.txt".to_string()], "the setup shows as a change");
        let status = sh("git status --porcelain", &dir2, GIT_TIMEOUT).unwrap().text;
        assert!(status.contains("?? bug.txt"), "counting the changes stages none of them: {status}");
        assert_eq!(judge(&review, &dir, "bug at a.txt:9", &[], &[]), Some(Failure::ReviewMissed));
        assert_eq!(judge(&review, &dir, "- **bug** `a.txt:2`", &[], &[]), None);
    }

    #[test]
    fn a_listed_answer_is_scored_by_precision_and_recall() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        std::fs::create_dir_all(hidden(&dir)).unwrap();
        std::fs::write(hidden(&dir).join("expected.txt"), "src/a.ts:2\nsrc/a.ts:5\nsrc/b.ts:1\n").unwrap();
        let expected = "{hidden}/expected.txt".to_string();
        let answer = "Found 3:\n- `src/a.ts:2` — x\n- src/b.ts:1 — y\n- src/c.ts:9 — z (wrong)\n";
        let (precision, recall) = list_score(&expected, &dir, answer).unwrap();
        assert!((precision - 2.0 / 3.0).abs() < 1e-9 && (recall - 2.0 / 3.0).abs() < 1e-9);
        let all = "src/a.ts:2, src/a.ts:5 and src/b.ts:1";
        assert_eq!(list_score(&expected, &dir, all), Some((1.0, 1.0)));
        assert_eq!(list_score("{hidden}/missing.txt", &dir, all), None);
    }
}

#[cfg(test)]
mod empty_list_tests {
    #[test]
    fn clean_audit_is_correct_only_without_reported_places() {
        let tmp = tempfile::tempdir().unwrap();
        let expected = tmp.path().join("expected.txt");
        std::fs::write(&expected, "").unwrap();
        assert_eq!(super::list_score(expected.to_str().unwrap(), tmp.path(), "No findings."), Some((1.0, 1.0)));
        assert_eq!(super::list_score(expected.to_str().unwrap(), tmp.path(), "src/a.py:3"), Some((0.0, 1.0)));
    }
}
