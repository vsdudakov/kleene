//! The audit's harness step: the search the plan named, run over the whole
//! project; the candidates judged in parts by parallel model calls, each
//! with only its part; the findings kept in a list of the harness's own;
//! the report asked from that list.

use super::candidates::{self, Candidate};
use crate::engine::{Engine, Run};
use crate::events::Event;
use crate::model::{Request, Usage};
use crate::tools::ToolView;
use regex::Regex;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Instant;

/// The calls whose strings are usually already handled, when the plan names none.
const USUAL_EXCLUDES: &[&str] = &["t", "tr", "i18n", "gettext", "_", "translate", "say"];
/// Candidates looked at in all, at most.
const MOST_CANDIDATES: usize = 3_000;

static FINDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:-\s*)?Finding:\s*`?([^\s:`]+):(\d+)`?\s*[—-]+\s*(.+?)\s*$").expect("valid regex")
});

/// What the plan says: how to search, and the question for each candidate.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub pattern: Option<String>,
    pub globs: Vec<String>,
    pub exclude_calls: Vec<String>,
    pub judge: String,
}

pub fn plan_of(answer: &str) -> Plan {
    let field = |name: &str| {
        answer.lines().find_map(|l| l.trim().strip_prefix(name).map(|r| r.trim().trim_matches('`').to_string()))
    };
    let list = |v: Option<String>| -> Vec<String> {
        v.map(|v| v.split(',').map(|s| s.trim().trim_matches('`').to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    };
    let search = field("Search:").unwrap_or_default();
    let pattern = search.strip_prefix("matches").map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    Plan {
        pattern,
        globs: list(field("Globs:")),
        exclude_calls: list(field("Exclude calls:")),
        judge: field("Judge:").unwrap_or_default(),
    }
}

/// A finding a judge reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub line: usize,
    pub what: String,
}

pub fn findings_of(answer: &str) -> Vec<Finding> {
    FINDING
        .captures_iter(answer)
        .filter_map(|c| Some(Finding { path: c[1].to_string(), line: c[2].parse().ok()?, what: c[3].to_string() }))
        .collect()
}

/// The candidates in parts of at most `room` characters, each with the line around it.
pub fn chunks(root: &std::path::Path, found: &[Candidate], room: usize) -> Vec<String> {
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut parts = Vec::new();
    let mut part = String::new();
    for c in found {
        let lines = texts.entry(c.path.clone()).or_insert_with(|| {
            std::fs::read_to_string(root.join(&c.path)).unwrap_or_default().lines().map(String::from).collect()
        });
        let at = c.line.saturating_sub(1);
        let around: Vec<String> = (at.saturating_sub(1)..(at + 2).min(lines.len()))
            .map(|i| format!("  {:>5} | {}", i + 1, lines[i]))
            .collect();
        let entry = format!("{}:{}: {}\n{}\n", c.path, c.line, c.text, around.join("\n"));
        if !part.is_empty() && part.len() + entry.len() > room {
            parts.push(std::mem::take(&mut part));
        }
        part.push_str(&entry);
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

impl Engine<'_> {
    pub(crate) fn audit(&mut self, run: &mut Run<'_>) {
        let plan = plan_of(run.conversation.last_answer().unwrap_or_default());
        run.audit_complete = Some(false);
        let mut files = crate::code_index::project_files(&self.config.root);
        if files.is_empty() {
            // Not a git repository: every file outside build folders.
            files = super::super::samples::walk(&self.config.root, &self.config.root);
        }
        let source: Vec<String> = if plan.globs.is_empty() {
            ["*.rs", "*.py", "*.ts", "*.tsx", "*.js", "*.jsx", "*.go", "*.java", "*.kt", "*.rb", "*.swift"]
                .iter()
                .map(|g| (*g).to_string())
                .collect()
        } else {
            plan.globs.clone()
        };
        let unreadable: Vec<_> = candidates::select(&files, &source)
            .into_iter()
            .filter(|p| std::fs::read_to_string(self.config.root.join(p)).is_err())
            .cloned()
            .collect();
        let found = if let Some(pattern) = &plan.pattern {
            candidates::matches(&self.config.root, &files, &source, pattern, false)
                .or_else(|_| candidates::matches(&self.config.root, &files, &source, pattern, true))
                .unwrap_or_default()
        } else {
            let excludes: Vec<String> = if plan.exclude_calls.is_empty() {
                USUAL_EXCLUDES.iter().map(|e| (*e).to_string()).collect()
            } else {
                plan.exclude_calls.clone()
            };
            candidates::literals_with(&self.config.languages, &self.config.root, &files, &source, &excludes, 2)
        };
        let total = found.len();
        let found: Vec<Candidate> = found.into_iter().take(MOST_CANDIDATES).collect();
        let parts = chunks(&self.config.root, &found, self.source_chars() / 2);
        let judge = self.library.fragment("audit-judge.md").unwrap_or_default();
        let question =
            if plan.judge.is_empty() { run.task.clone() } else { format!("{}\nFor each: {}", run.task, plan.judge) };
        let limits = self.config.limits;
        let (mut findings, mut calls, mut tokens, mut covered): (Vec<Finding>, u32, u64, usize) = (Vec::new(), 0, 0, 0);
        let at_once = self.config.max_agents.max(1).min(limits.audit_calls.max(1) as usize);
        for batch in parts.chunks(at_once) {
            if calls >= limits.audit_calls || tokens >= limits.audit_tokens || self.interrupt.is_raised() {
                break;
            }
            let model = self.model;
            let interrupt = self.interrupt;
            let answers: Vec<Option<(String, Usage, u64)>> = std::thread::scope(|scope| {
                let jobs: Vec<_> = batch
                    .iter().take(limits.audit_calls.saturating_sub(calls) as usize)
                    .map(|part| {
                        let messages = [
                            json!({"role": "system", "content": judge.trim()}),
                            json!({"role": "user", "content": format!("Request: {question}\n\nCandidates (path:line: text, then the lines around it):\n{part}")}),
                        ];
                        scope.spawn(move || {
                            let tools = json!([]);
                            let started = Instant::now();
                            let request = Request { messages: &messages, tools: &tools, effort: crate::model::Effort::Low, max_tokens: 4096, require_tool: false };
                            let reply = model.complete(&request, interrupt, &mut |_| {}).ok()?;
                            if reply.interrupted || reply.finish.as_deref() == Some("length") { return None; }
                            Some((reply.content, reply.usage.unwrap_or_default(), started.elapsed().as_millis() as u64))
                        })
                    })
                    .collect();
                jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
            });
            for (content, usage, ms) in answers.into_iter().flatten() {
                calls += 1;
                covered += 1;
                tokens += usage.prompt + usage.completion;
                run.stats.model_calls += 1;
                run.stats.tokens_sent += usage.prompt;
                run.stats.tokens_received += usage.completion;
                self.emit(
                    run,
                    Event::ModelUsage {
                        ttft_ms: 0,
                        ms,
                        prompt: usage.prompt,
                        cached: usage.cached,
                        completion: usage.completion,
                    },
                );
                for f in findings_of(&content) {
                    if found.iter().any(|c| c.path == f.path && c.line == f.line)
                        && !findings.iter().any(|g| g.path == f.path && g.line == f.line)
                    {
                        findings.push(f);
                    }
                }
                let title = format!("Audit chunk {covered}/{} · {} findings", parts.len(), findings.len());
                self.emit(run, Event::ToolFinished { title, ok: true, view: ToolView::Summary(String::new()) });
            }
        }
        findings.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        run.audit_complete = Some(covered == parts.len() && found.len() == total && unreadable.is_empty());
        let mut draft = report_draft(&findings, total, found.len(), covered, parts.len());
        if !unreadable.is_empty() {
            draft.push_str(&format!("\nUnreadable inputs (audit is partial): {}", unreadable.join(", ")));
        }
        if found.len() < total {
            draft.push_str(&format!("\nCandidate limit omitted {} candidates; audit is partial.", total - found.len()));
        }
        run.draft = Some(draft);
        let mut report = format!(
            "{} audit: {} candidates, {covered}/{} parts covered, {} findings.\n",
            if run.audit_complete == Some(true) { "Complete" } else { "Partial" },
            total,
            parts.len(),
            findings.len()
        );
        for finding in &findings {
            report.push_str(&format!("- {}:{} — {}\n", finding.path, finding.line, finding.what));
        }
        if !unreadable.is_empty() {
            report.push_str(&format!("Unreadable inputs: {}\n", unreadable.join(", ")));
        }
        if found.len() < total {
            report.push_str(&format!("{} candidates omitted by the limit.\n", total - found.len()));
        }
        run.audit_report = Some(report);
    }
}

/// What the report call is given: the findings by file, and what was covered.
fn report_draft(findings: &[Finding], total: usize, looked: usize, covered: usize, parts: usize) -> String {
    let mut text = format!(
        "The harness searched the project: {total} candidates, {looked} judged in {covered} of {parts} parts. Findings: {}.\n",
        findings.len()
    );
    let mut by_file: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for f in findings {
        by_file.entry(f.path.as_str()).or_default().push(f);
    }
    for (path, list) in by_file {
        text.push_str(&format!("\n{path} ({}):\n", list.len()));
        for f in list {
            text.push_str(&format!("- {}:{} — {}\n", f.path, f.line, f.what));
        }
    }
    if covered < parts {
        text.push_str(&format!("\nThe budget ran out after {covered} of {parts} parts: say what was not covered.\n"));
    }
    text.push_str("\nWrite the report from this list only: the counts, then the findings grouped by file, each with path:line. Add nothing that is not in the list.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_and_findings_are_read_from_their_lines() {
        let p = plan_of(
            "Search: literals\nGlobs: src/*.ts, app/*.tsx\nExclude calls: t, tr!\nJudge: user-facing and untranslated?",
        );
        assert_eq!(p.pattern, None);
        assert_eq!(p.globs, ["src/*.ts", "app/*.tsx"]);
        assert_eq!(p.exclude_calls, ["t", "tr!"]);
        assert_eq!(plan_of("Search: matches \\.unwrap\\(\\)").pattern.as_deref(), Some("\\.unwrap\\(\\)"));
        let f = findings_of(
            "Finding: src/a.ts:2 — \"Save\" — not translated\n- Finding: `src/b.ts:10` - x - y\nNo findings.",
        );
        assert_eq!(f.len(), 2);
        assert_eq!((f[1].path.as_str(), f[1].line), ("src/b.ts", 10));
        let draft = report_draft(&f, 5, 5, 1, 2);
        assert!(draft.contains("src/a.ts (1):") && draft.contains("budget ran out after 1 of 2"), "{draft}");
    }

    #[test]
    fn candidates_are_cut_into_parts_that_fit() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.ts"), "x\ny = \"Hello\"\nz\n").unwrap();
        let found: Vec<Candidate> =
            (0..10).map(|_| Candidate { path: "a.ts".into(), line: 2, text: "Hello".into() }).collect();
        let parts = chunks(tmp.path(), &found, 200);
        assert!(parts.len() > 1 && parts.iter().all(|p| p.len() <= 200), "{parts:?}");
        assert!(parts[0].contains("a.ts:2: Hello") && parts[0].contains("    2 | y = \"Hello\""));
    }
}
