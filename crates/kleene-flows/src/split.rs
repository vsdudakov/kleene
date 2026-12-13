//! Splitting a task into units that can run in parallel, from structure the
//! harness can check: files that reference each other stay together, units
//! that would write the same file are merged, and the split happens only when
//! the expected saving beats its cost. Pure functions; the engine and the
//! agents supervisor do the running.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub mod graph;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    #[default]
    Write,
}

/// One unit of work for a child agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    #[serde(default)]
    pub access: Access,
    /// Context may overlap; only `files` grants a write lease.
    #[serde(default)]
    pub read_files: Vec<String>,
    #[serde(default)]
    pub baseline: Option<String>,
    pub name: String,
    pub flow: String,
    pub task: String,
    /// The files it may change (its write lease) or look at (a review's share).
    pub files: Vec<String>,
    /// A narrower check for this unit, where one is known.
    pub check: Option<String>,
    /// Where a review unit reads: the checkout its parent reviews (a pull
    /// request's temporary worktree, say); the session's root when absent.
    #[serde(default)]
    pub root: Option<std::path::PathBuf>,
}

/// When splitting pays: settings of [`decide`].
#[derive(Clone, Copy, Debug)]
pub struct SplitConfig {
    /// Independent from the model concurrency limit; one writer until measured.
    pub write_branches: usize,
    pub enabled: bool,
    /// A review splits only when the diff changes at least this many lines.
    pub review_lines: usize,
    /// What one unit's run is expected to take, in seconds.
    pub unit_secs: u64,
    /// What splitting and merging cost, in seconds.
    pub overhead_secs: u64,
}

impl Default for SplitConfig {
    fn default() -> SplitConfig {
        SplitConfig { write_branches: 1, enabled: true, review_lines: 300, unit_secs: 20, overhead_secs: 10 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Parallel,
    /// Why not, in words for the person.
    Sequential(String),
}

/// Parallel only for two or more units whose saving beats the overhead.
pub fn decide(units: usize, config: &SplitConfig) -> Decision {
    if !config.enabled {
        return Decision::Sequential("splitting is off".into());
    }
    if units < 2 {
        return Decision::Sequential("there is one independent unit".into());
    }
    let saving = (units as u64 - 1) * config.unit_secs;
    if saving <= config.overhead_secs {
        return Decision::Sequential(format!("{units} units save ~{saving}s, less than splitting costs"));
    }
    Decision::Parallel
}

/// File reviews an agent of its own (Claude Code, Codex) is given other agents for.
pub const AGENT_REVIEW_FILES: usize = 15;
/// Parts of a task such a model is given other agents for.
pub const AGENT_UNITS: usize = 4;

/// Whether `units` are worth agents of their own to `model`. A served model's context is small and
/// its server answers many at once, so any two are. An agent (`claude`, `codex`) holds a whole change
/// in one conversation, and each agent beside it is a program that reads the project again: only a
/// large piece of work is (`review`: [`AGENT_REVIEW_FILES`] files; else [`AGENT_UNITS`] parts).
pub fn worth_agents(model: &str, units: usize, review: bool) -> bool {
    if crate::model::cli::parse(model).is_none() {
        return units >= 2;
    }
    units >= if review { AGENT_REVIEW_FILES } else { AGENT_UNITS }
}

/// Whether a review of files of `bytes` in all fits one conversation of `prompt_tokens`. Each file is
/// there twice (as what changed and as numbered source), beside what it depends on and what the model
/// reads for itself: a quarter of the room is what the files themselves may take. Eleven files of
/// 136 KB did not fit 123K tokens, and the review stopped at the last of them.
pub fn one_conversation_holds(bytes: usize, prompt_tokens: usize) -> bool {
    bytes.saturating_mul(4) <= prompt_tokens.saturating_mul(3)
}

/// Files one review agent takes at most, however small they are.
pub const AGENT_FILES: usize = 12;

/// The files of a review in the groups its agents take. A served model takes one file each. An agent
/// (`claude`, `codex`) takes neighbours together, in the order of their paths, as many as one
/// conversation holds ([`one_conversation_holds`]) and [`AGENT_FILES`] at most, and a group does not
/// run on from one folder into the next unless the folder's own files are few. A whole project of
/// 182 files was 182 programs, each reading the project again.
pub fn review_groups(model: &str, files: &[(String, usize)], prompt_tokens: usize) -> Vec<Vec<String>> {
    if crate::model::cli::parse(model).is_none() {
        return files.iter().map(|(path, _)| vec![path.clone()]).collect();
    }
    let folder = |path: &str| path.rsplit_once('/').map_or("", |(folder, _)| folder).to_string();
    let mut sorted: Vec<&(String, usize)> = files.iter().collect();
    sorted.sort_by(|a, b| (folder(&a.0), &a.0).cmp(&(folder(&b.0), &b.0)));
    let (mut groups, mut group, mut bytes): (Vec<Vec<String>>, Vec<String>, usize) = (Vec::new(), Vec::new(), 0);
    for (path, size) in sorted {
        // (A few files of one folder do not make a group of their own: they go on with their neighbours.)
        let apart = group.last().is_some_and(|last| folder(last) != folder(path)) && group.len() >= AGENT_FILES / 3;
        let full = group.len() >= AGENT_FILES || !one_conversation_holds(bytes + size, prompt_tokens);
        if !group.is_empty() && (apart || full) {
            groups.push(std::mem::take(&mut group));
            bytes = 0;
        }
        group.push(path.clone());
        bytes += size;
    }
    if !group.is_empty() {
        groups.push(group);
    }
    groups
}

/// Groups of items, joined wherever `related(a, b)` holds (union–find).
pub fn groups(count: usize, related: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..count).collect();
    for a in 0..count {
        for b in a + 1..count {
            if related(a, b) {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[rb] = ra;
            }
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    for i in 0..count {
        let r = root(&mut parent, i);
        if let Some(g) = roots.iter().position(|x| *x == r) {
            out[g].push(i);
        } else {
            roots.push(r);
            out.push(vec![i]);
        }
    }
    out
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// One failing test of a check's output, with the text that tells about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub test: String,
    pub text: String,
}

static CARGO_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^---- (\S+) stdout ----$").expect("valid regex"));
static PYTEST_FAILED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^FAILED (\S+::\S+)").expect("valid regex"));
static PYTEST_BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^_{3,} (\S+) _{3,}$").expect("valid regex"));

/// The failures of a cargo or pytest run, each with its own part of the output.
pub fn failures(output: &str) -> Vec<Failure> {
    let cargo = blocks(output, &CARGO_BLOCK);
    if !cargo.is_empty() {
        return cargo;
    }
    let mut found = blocks(output, &PYTEST_BLOCK);
    let ids: Vec<String> = PYTEST_FAILED.captures_iter(output).map(|c| c[1].to_string()).collect();
    for f in &mut found {
        if let Some(id) = ids.iter().find(|id| id.ends_with(&format!("::{}", f.test))) {
            f.test.clone_from(id);
        }
    }
    found
}

fn blocks(output: &str, header: &Regex) -> Vec<Failure> {
    let starts: Vec<(usize, String)> =
        header.captures_iter(output).filter_map(|c| Some((c.get(0)?.start(), c[1].to_string()))).collect();
    starts
        .iter()
        .enumerate()
        .map(|(i, (at, test))| {
            let end = starts.get(i + 1).map_or(output.len(), |(next, _)| *next);
            Failure { test: test.clone(), text: output[*at..end].to_string() }
        })
        .collect()
}

/// A check narrowed to `tests`, where the check's tool allows it.
pub fn narrowed_check(check: &str, tests: &[String]) -> Option<String> {
    let names = tests.join(" ");
    if check.starts_with("cargo test") {
        return Some(format!("{check} -- {names}"));
    }
    if check.contains("pytest") && tests.iter().all(|t| t.contains("::")) {
        return Some(format!("python3 -m pytest -q {names}"));
    }
    None
}

/// A unit a model proposed: its goal and the files it will touch.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Proposed {
    pub goal: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<usize>,
}

/// The units of a planning answer: the first JSON array in it.
pub fn proposed(answer: &str) -> Vec<Proposed> {
    let Some(start) = answer.find('[') else { return Vec::new() };
    let Some(end) = answer.rfind(']') else { return Vec::new() };
    if end < start {
        return Vec::new();
    }
    serde_json::from_str(&answer[start..=end]).unwrap_or_default()
}

/// Proposed units merged until independent: units sharing a file, or whose
/// files reference each other (`related_files`), become one.
pub fn independent(units: &[Proposed], related_files: impl Fn(&str, &str) -> bool) -> Vec<Proposed> {
    let sets: Vec<BTreeSet<&str>> = units.iter().map(|u| u.files.iter().map(String::as_str).collect()).collect();
    let joined = groups(units.len(), |a, b| {
        sets[a].is_empty()
            || sets[b].is_empty()
            || !sets[a].is_disjoint(&sets[b])
            || sets[a].iter().any(|x| sets[b].iter().any(|y| related_files(x, y) || related_files(y, x)))
    });
    joined
        .into_iter()
        .map(|g| {
            let goal = g.iter().map(|i| units[*i].goal.as_str()).collect::<Vec<_>>().join("; ");
            let mut files: Vec<String> = g.iter().flat_map(|i| units[*i].files.clone()).collect();
            files.sort();
            files.dedup();
            Proposed { goal, files, depends_on: Vec::new() }
        })
        .collect()
}

static FINDING_PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\w./-]+\.\w+):(\d+)").expect("valid regex"));

/// Several reviews as one: findings in order of severity, one per place.
pub fn merge_reviews(answers: &[String]) -> String {
    let mut findings: Vec<(usize, String)> = Vec::new();
    let mut places: BTreeSet<String> = BTreeSet::new();
    for answer in answers {
        for block in finding_blocks(answer) {
            let place = FINDING_PLACE.captures(&block).map(|c| format!("{}:{}", &c[1], &c[2]));
            if place.as_ref().is_some_and(|p| !places.insert(p.clone())) {
                continue;
            }
            findings.push((severity(&block), block));
        }
    }
    if findings.is_empty() {
        return "No findings.".into();
    }
    findings.sort_by_key(|(s, _)| *s);
    findings.into_iter().map(|(_, b)| b).collect::<Vec<_>>().join("\n")
}

/// A review's findings: each starts at a line naming bug, risk or nit.
fn finding_blocks(answer: &str) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    for line in answer.lines() {
        if line.trim_start().starts_with("Outcome:") || line.trim() == "No findings." {
            continue;
        }
        let starts = severity(line) < 3 && !line.starts_with(' ');
        match blocks.last_mut() {
            Some(b) if !starts => {
                b.push('\n');
                b.push_str(line);
            }
            _ if starts => blocks.push(line.to_string()),
            _ => {}
        }
    }
    blocks.into_iter().map(|b| b.trim_end().to_string()).collect()
}

fn severity(text: &str) -> usize {
    let head = text.lines().next().unwrap_or_default().to_lowercase();
    ["bug", "risk", "nit"].iter().position(|w| head.contains(w)).unwrap_or(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_reviews_neighbours_together_and_a_served_model_one_file_each() {
        let files: Vec<(String, usize)> = (0..30)
            .map(|i| (format!("src/ui/f{i:02}.rs"), 2_000))
            .chain((0..5).map(|i| (format!("src/voice/v{i}.rs"), 2_000)))
            .chain([("src/big.rs".to_string(), 500_000), ("Cargo.toml".to_string(), 300)])
            .collect();
        let served = review_groups("qwen3-coder", &files, 122_880);
        assert!(served.len() == files.len() && served.iter().all(|g| g.len() == 1));
        let groups = review_groups("codex", &files, 122_880);
        let all: Vec<&String> = groups.iter().flatten().collect();
        assert_eq!(all.len(), files.len(), "every file is in one group");
        assert!(groups.len() <= 7, "{} groups", groups.len());
        assert!(groups.iter().all(|g| g.len() <= AGENT_FILES));
        // (A file that fills a conversation by itself is a group by itself; a folder's files stay together.)
        assert!(groups.contains(&vec!["src/big.rs".to_string()]));
        let voice = groups.iter().find(|g| g.contains(&"src/voice/v0.rs".to_string())).unwrap();
        assert!((0..5).all(|i| voice.contains(&format!("src/voice/v{i}.rs"))));
        assert!(!voice.iter().any(|p| p.starts_with("src/ui/")), "{voice:?}");
        // (Small files of 60 KB each: two hold, a third does not.)
        let heavy: Vec<(String, usize)> = (0..4).map(|i| (format!("a/h{i}.rs"), 40_000)).collect();
        assert_eq!(review_groups("claude", &heavy, 122_880).iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
    }

    #[test]
    fn a_review_is_one_conversation_s_while_its_files_take_a_quarter_of_the_room_at_most() {
        assert!(one_conversation_holds(60_000, 122_880));
        assert!(one_conversation_holds(92_160, 122_880));
        assert!(!one_conversation_holds(135_763, 122_880), "the eleven files that did not fit");
        assert!(!one_conversation_holds(1, 0));
    }

    #[test]
    fn an_agent_is_given_other_agents_for_large_work_only_and_a_served_model_for_any_two() {
        for served in ["qwen3-coder", "gpt-oss:20b"] {
            assert!(!worth_agents(served, 1, true));
            assert!(worth_agents(served, 2, true) && worth_agents(served, 2, false));
        }
        for agent in ["claude", "claude:haiku", "codex"] {
            assert!(!worth_agents(agent, 7, true), "seven files are one conversation's");
            assert!(!worth_agents(agent, AGENT_REVIEW_FILES - 1, true));
            assert!(worth_agents(agent, AGENT_REVIEW_FILES, true));
            assert!(!worth_agents(agent, AGENT_UNITS - 1, false));
            assert!(worth_agents(agent, AGENT_UNITS, false));
        }
    }

    #[test]
    fn the_gain_decides() {
        let c = SplitConfig::default();
        assert_eq!(decide(3, &c), Decision::Parallel);
        assert!(matches!(decide(1, &c), Decision::Sequential(_)));
        let costly = SplitConfig { overhead_secs: 60, ..c };
        assert!(matches!(decide(2, &costly), Decision::Sequential(r) if r.contains("less than")));
        assert!(matches!(decide(4, &SplitConfig { enabled: false, ..c }), Decision::Sequential(_)));
    }

    #[test]
    fn related_items_end_in_one_group() {
        let g = groups(5, |a, b| (a, b) == (0, 3) || (a, b) == (3, 4));
        assert_eq!(g, vec![vec![0, 3, 4], vec![1], vec![2]]);
    }

    #[test]
    fn cargo_and_pytest_failures_are_told_apart() {
        let cargo = "running 2 tests\n\nfailures:\n\n---- tax::tests::rate stdout ----\npanicked at src/tax.rs:9:5\n\n---- stock::tests::left stdout ----\npanicked at src/stock.rs:4:5\n\nfailures:\n";
        let f = failures(cargo);
        assert_eq!(f.iter().map(|f| f.test.as_str()).collect::<Vec<_>>(), ["tax::tests::rate", "stock::tests::left"]);
        assert!(f[0].text.contains("src/tax.rs") && !f[0].text.contains("src/stock.rs"));
        let pytest = "____ test_a ____\nE assert 1\ntimeparse/d.py:3\n____ test_b ____\nE assert 2\nFAILED tests/t.py::test_a - x\nFAILED tests/t.py::test_b - y\n";
        let f = failures(pytest);
        assert_eq!(f.iter().map(|f| f.test.as_str()).collect::<Vec<_>>(), ["tests/t.py::test_a", "tests/t.py::test_b"]);
        assert_eq!(narrowed_check("cargo test -q", &["a::b".into()]).as_deref(), Some("cargo test -q -- a::b"));
        assert_eq!(
            narrowed_check("python3 -m pytest -q", &["t.py::x".into()]).as_deref(),
            Some("python3 -m pytest -q t.py::x")
        );
        assert_eq!(narrowed_check("npx tsc", &["x".into()]), None);
    }

    #[test]
    fn overlapping_or_related_units_are_merged() {
        let answer = r#"Plan: [{"goal": "a", "files": ["src/a.rs"]}, {"goal": "b", "files": ["src/b.rs"]},
            {"goal": "c", "files": ["src/a.rs", "src/c.rs"]}, {"goal": "d", "files": ["src/d.rs"]}]"#;
        let units = proposed(answer);
        assert_eq!(units.len(), 4);
        let merged = independent(&units, |x, y| x == "src/b.rs" && y == "src/d.rs");
        let files: Vec<Vec<String>> = merged.iter().map(|u| u.files.clone()).collect();
        assert_eq!(
            files,
            vec![vec!["src/a.rs".to_string(), "src/c.rs".into()], vec!["src/b.rs".into(), "src/d.rs".into()]]
        );
        assert_eq!(merged[0].goal, "a; c");
        assert!(proposed("no plan").is_empty());
        let unknown = vec![
            Proposed { goal: "x".into(), files: vec![], depends_on: vec![] },
            Proposed { goal: "y".into(), files: vec!["a".into()], depends_on: vec![] },
        ];
        assert_eq!(independent(&unknown, |_, _| false).len(), 1, "a unit that names no files cannot be checked");
    }

    #[test]
    fn reviews_merge_without_duplicates_bugs_first() {
        let a = "- **nit** `src/a.rs:3` — naming.\n- **bug** `src/b.rs:7` — drops a line.\n  Fix: remove skip.\nOutcome: done";
        let b = "- **bug** `src/b.rs:7` — same bug.\n- **risk** `src/c.rs:1` — unchecked.\nOutcome: done";
        let merged = merge_reviews(&[a.into(), b.into()]);
        let heads: Vec<&str> = merged.lines().filter(|l| l.starts_with('-')).collect();
        assert_eq!(
            heads,
            [
                "- **bug** `src/b.rs:7` — drops a line.",
                "- **risk** `src/c.rs:1` — unchecked.",
                "- **nit** `src/a.rs:3` — naming."
            ]
        );
        assert!(merged.contains("  Fix: remove skip."));
        assert_eq!(merge_reviews(&["No findings.\nOutcome: done".into()]), "No findings.");
    }
}
