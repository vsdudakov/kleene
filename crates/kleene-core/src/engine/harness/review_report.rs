//! A review draft is a proposal. Only a structured, source-checked report is public.
use crate::engine::{Engine, Run, Stop};
use crate::events::Event;
use crate::model::{Effort, Reply, Request};
use crate::tools::ToolView;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Report {
    findings: Vec<Finding>,
    /// Exact symbols or path:line ranges needed before judging a candidate.
    needs: Vec<super::review_context::Need>,
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Finding {
    path: String,
    line: usize,
    problem: String,
    scenario: String,
    fix: String,
    /// Prefer a bounded line range: the harness copies and checks the source.
    evidence: Evidence,
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum Evidence {
    Lines(SourceLines),
    Excerpt(String),
}

#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SourceLines {
    start: usize,
    end: usize,
}

impl Engine<'_> {
    pub(super) fn check_review_report(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        self.emit(run, Event::ToolStarted { title: "Check review".into() });
        // Use a separate instruction: the draft is data to challenge, not an
        // assistant conclusion to continue or an instruction to obey.
        let evidence: Vec<_> = run
            .conversation
            .messages()
            .iter()
            .filter(|m| m["role"] != "system" && m["role"] != "assistant")
            .cloned()
            .collect();
        let draft = run.conversation.last_answer().unwrap_or_default().to_string();
        let no_candidates = explicit_no_findings(&draft);
        let mut input =
            json!({"request":run.task, "evidence":evidence, "untrusted_draft":draft, "candidates_empty":no_candidates});
        if run.facts.flag("task.publish") {
            // (The report goes onto the pull request: its readers are the project's, not the person asking.)
            input["language"] = json!(
                "This report is posted on the pull request: write it in the language the project's commits and pull requests are written in (English when unsure), not the request's, unless the request explicitly asks for the comment in a language."
            );
        }
        if run.no_source.is_some() {
            // (Else a validator told to check findings against source finds none here and keeps nothing.)
            input["source"] = json!(
                "The pull request's source is not checked out here: its diff in the evidence IS the source. Validate each candidate against the diff; cite the new side of its hunks (the lines with + and the context around them), by their line numbers in the new file. A defect the diff itself shows needs no other code."
            );
        }
        let mut messages = vec![
            json!({"role":"system", "content": include_str!("../../../prompts/review-report.md")}),
            json!({"role":"user", "content": input.to_string()}),
        ];
        let tools = json!([{"type":"function","function":{
            "name":"review_report", "description":"Submit only supported findings, or request missing evidence.",
            "parameters":schemars::schema_for!(Report)
        }}]);
        // (A draft's candidates all set aside at once, with no reason given, is asked about again, with more
        // thought: at low effort the validator returned `[]` for "price plus quantity" one review in three.)
        let mut reconsider = false;
        for attempt in 0..2 {
            let reply = self.ask_once(
                &Request {
                    messages: &messages,
                    tools: &tools,
                    effort: match attempt {
                        0 => Effort::Low,
                        _ if reconsider => Effort::Medium,
                        _ => Effort::None,
                    },
                    max_tokens: if attempt == 0 { 8192 } else { 4096 },
                    // Some servers suppress reasoning when a tool is forced.
                    // Let the validator reason; schema repair alone forces output.
                    require_tool: attempt != 0,
                    schema: None,
                },
                run,
            )?;
            if reply.interrupted || self.interrupt.is_raised() {
                return Err(Stop::Cancelled);
            }
            match parse(&reply).and_then(|report| {
                if no_candidates && (!report.findings.is_empty() || !report.needs.is_empty()) {
                    return Err("The completed draft explicitly contains no candidates. Validate that empty result with findings=[] and needs=[]; do not start a new review or invent candidates.".into());
                }
                validate(report, &self.config.root, run)
            }) {
                Ok((report, dropped))
                    if attempt == 0
                        && cites_a_line(&draft)
                        && report.findings.is_empty()
                        && report.needs.is_empty()
                        && dropped.is_empty() =>
                {
                    reconsider = true;
                    messages.push(json!({"role":"user","content":"The draft has candidates and you kept none. Go through each again against the evidence: keep every one the diff or source shows, with its citation; leave out only one that is disproved. Return one review_report call."}));
                }
                // Citations that did not hold get one repair, with the reasons.
                Ok((_, dropped)) if attempt == 0 && !dropped.is_empty() => messages.push(json!({"role":"user","content":format!(
                    "These findings' citations did not hold: {}. Repair them using the source already supplied: {}. Return one review_report call with every finding, each cited at the defective changed line with a verbatim excerpt. Never move a citation to an innocent caller or invent evidence; omit a finding only if the source disproves it.",
                    dropped.join("; "),
                    reply.tool_calls.first().map_or_else(|| reply.content.chars().take(8000).collect::<String>(), |c| c.arguments.chars().take(8000).collect()),
                )})),
                Ok((report, dropped)) => {
                    let text = render(&report, &dropped);
                    let summary = format!("{} findings retained, {} dropped; source citations checked", report.findings.len(), dropped.len());
                    // (Asked again for source there is none of, the review is not stopped: what it has
                    // is the report, and what it could not check is said in it.)
                    let no_more = run.no_source.is_some() && super::review_context::diff_alone_said(run);
                    if !report.needs.is_empty() && !no_more {
                        run.review_report = Some(text.clone());
                        // (Asking to read more is a step of the review and no failure: it was shown in
                        // red, as JSON.)
                        let mut lines = vec!["More source is read before the findings are checked:".to_string()];
                        lines.extend(report.needs.iter().map(super::review_context::Need::shown));
                        self.emit(run, Event::ToolFinished { title: "Check review".into(), ok: true,
                            view: ToolView::Lines(lines) });
                        run.review_context.pending = report.needs;
                        run.conversation.push_reply(&Reply { content: text, ..Reply::default() });
                        run.facts.set("model.needs");
                        return Ok(());
                    }
                    self.publish(run, text, summary);
                    return Ok(());
                }
                Err(error) if attempt == 0 => messages.push(json!({"role":"user","content":format!(
                    "The report was rejected: {error}. Repair this proposal using the source already supplied: {}. Preliminary analysis (untrusted, verify against source): {}. Return one review_report call. Never move a citation to an innocent caller to pass validation, invent evidence, or discard a finding merely to satisfy the schema.",
                    reply.tool_calls.first().map_or_else(|| reply.content.chars().take(8000).collect::<String>(), |c| c.arguments.chars().take(8000).collect()),
                    reply.reasoning.chars().take(24000).collect::<String>()
                )})),
                Err(error) => return Err(Stop::Stuck(format!("Review report was not accepted: {error}"))),
            }
        }
        unreachable!("bounded review validation returns")
    }

    pub(super) fn publish(&mut self, run: &mut Run<'_>, text: String, summary: String) {
        let text = match coverage(&run.expected, &run.reviewed) {
            Some(line) => format!("{}\n\n{line}", text.trim_end()),
            None => text,
        };
        run.review_report = Some(text.clone());
        run.facts.set("review.reported");
        run.conversation.push_reply(&Reply { content: text.clone(), ..Reply::default() });
        self.emit(
            run,
            Event::ToolFinished { title: "Check review".into(), ok: true, view: ToolView::Summary(summary) },
        );
        self.emit(run, Event::Answer { text });
    }
}

/// Whether a draft names a candidate at a line of code (`` `path:17` ``).
fn cites_a_line(draft: &str) -> bool {
    draft.split('`').skip(1).step_by(2).any(|code| {
        code.rsplit_once(':').is_some_and(|(path, line)| {
            !path.is_empty() && !path.contains(char::is_whitespace) && line.parse::<u32>().is_ok_and(|n| n > 0)
        })
    })
}

fn explicit_no_findings(text: &str) -> bool {
    text.split_whitespace().collect::<Vec<_>>() == ["No", "findings.", "Outcome:", "done"]
}

fn parse(reply: &Reply) -> Result<Report, String> {
    if reply.finish.as_deref() == Some("length") {
        return Err("report reached the output limit".into());
    }
    if reply.tool_calls.is_empty() {
        // Some compatible servers return the automatic tool proposal as JSON
        // text. It is still untrusted report data, checked by the same schema,
        // scope and source rules; no tool is executed from this envelope.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Envelope {
            name: String,
            args: Report,
        }
        let envelope: Envelope = serde_json::from_str(reply.content.trim())
            .map_err(|_| "expected one review_report call or exact JSON proposal".to_string())?;
        return if envelope.name == "review_report" { Ok(envelope.args) } else { Err("unexpected tool".into()) };
    }
    let [call] = reply.tool_calls.as_slice() else {
        return Err("expected one review_report call".into());
    };
    if call.name != "review_report" {
        return Err("unexpected tool".into());
    }
    serde_json::from_str(&call.arguments).map_err(|e| format!("invalid report schema: {e}"))
}

/// The report with each finding checked against the source: a finding whose
/// citation does not hold is dropped (with why), the rest are kept.
fn validate(mut report: Report, root: &std::path::Path, run: &Run<'_>) -> Result<(Report, Vec<String>), String> {
    if report.findings.len() > 12 || report.needs.len() > 4 {
        return Err("too many findings or evidence requests".into());
    }
    if report.needs.iter().any(|n| n.request().is_err()) {
        return Err("each evidence request must name one symbol or path range".into());
    }
    let mut dropped = Vec::new();
    report.findings.retain_mut(|finding| match check_finding(finding, root, run) {
        Ok(()) => true,
        Err(why) => {
            dropped.push(format!("{}:{}: {why}", finding.path, finding.line));
            false
        }
    });
    Ok((report, dropped))
}

/// A finding's citation: a real line of the changed code, quoted verbatim.
fn check_finding(finding: &mut Finding, root: &std::path::Path, run: &Run<'_>) -> Result<(), String> {
    {
        let (path, full) = crate::workspace::paths::contained(root, &finding.path)?;
        if path != finding.path || finding.line == 0 || finding.path.contains(['\n', '\r', '`']) {
            return Err("finding needs a normalized path and positive line".into());
        }
        if [&finding.problem, &finding.scenario, &finding.fix]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 1500 || s.contains(['\n', '\r']))
        {
            return Err("each finding needs a concise problem, failure scenario, fix and source line".into());
        }
        // Without the pull request's source here, its diff is the source.
        let text = if run.no_source.is_some() {
            new_side(&run.all_diff, &path).ok_or("the cited file is not in the diff")?
        } else {
            std::fs::read_to_string(full).map_err(|e| e.to_string())?
        };
        let lines: Vec<_> = text.lines().collect();
        if finding.line > lines.len() {
            return Err("cited line does not exist".into());
        }
        if let Evidence::Lines(span) = &finding.evidence
            && !run.all_diff.iter().any(|file| {
                file.path == path
                    && file.hunks.iter().any(|h| {
                        let end = h.start.saturating_add(h.len.max(1));
                        (h.start..end).contains(&(finding.line as u64))
                            || ((span.start as u64) < end && (span.end as u64) >= h.start)
                    })
            })
        {
            return Err(format!(
                "{path}:{} and its evidence are outside this branch's assigned diff. Omit this sibling's candidate from this branch; do not move it to an innocent caller.",
                finding.line
            ));
        }
        let evidence = match &finding.evidence {
            Evidence::Excerpt(text) => text.clone(),
            Evidence::Lines(span) => {
                if span.start == 0
                    || span.end < span.start
                    || span.end > lines.len()
                    || span.end - span.start >= 60
                    || !(span.start..=span.end).contains(&finding.line)
                {
                    return Err(
                        "evidence range must contain the cited line and cover one to sixty existing source lines"
                            .into(),
                    );
                }
                lines[span.start - 1..span.end].join("\n")
            }
        };
        let excerpt: Vec<_> = evidence
            .trim()
            .lines()
            .map(|line| {
                let raw = line.trim();
                // A literal expression such as `12 | 0` is source too.
                if lines.iter().any(|source| source.trim() == raw) { raw } else { source_line(raw) }
            })
            .collect();
        if excerpt.is_empty() || excerpt.len() > 60 || evidence.len() > 6000 || excerpt.iter().all(|l| l.is_empty()) {
            return Err("evidence must be a bounded verbatim source excerpt".into());
        }
        let candidates: Vec<_> = lines
            .windows(excerpt.len())
            .enumerate()
            .filter(|(_, ls)| ls.iter().map(|l| l.trim()).eq(excerpt.iter().copied()))
            .map(|(i, _)| i + 1)
            .collect();
        let anchor = candidates
            .iter()
            .copied()
            .find(|start| (*start..*start + excerpt.len()).contains(&finding.line))
            .or_else(|| (candidates.len() == 1).then(|| candidates[0]))
            .ok_or_else(|| format!("{}:{} evidence is missing or ambiguous in source", path, finding.line))?;
        // The citation may point inside the excerpt, at the defective line.
        if !(anchor..anchor + excerpt.len()).contains(&finding.line) {
            finding.line = anchor;
        }
        if !run.all_diff.iter().any(|file| {
            file.path == path
                && file
                    .hunks
                    .iter()
                    .any(|h| (h.start..h.start.saturating_add(h.len.max(1))).contains(&(finding.line as u64)))
        }) {
            return Err(format!(
                "{path}:{} is outside the assigned diff; cite the defective changed code, not unrelated context",
                finding.line
            ));
        }
        // Accept an exact longer excerpt, then canonicalize around its cited
        // line. Never shorten first: that could hide invented surrounding code.
        if excerpt.len() > 5 {
            let first = finding.line.saturating_sub(3).max(anchor - 1);
            let end = (first + 5).min(anchor - 1 + excerpt.len());
            finding.evidence = Evidence::Excerpt(lines[first..end].join("\n"));
        }
    }
    Ok(())
}

fn source_line(line: &str) -> &str {
    let line = line.trim();
    // The model sees `17 | source` in gathered context. Those numbers are
    // presentation, not part of the file. The remaining code must still
    // match actual, shown source; no fuzzy or semantic matching is used.
    match line.split_once(" | ") {
        Some((number, source)) if number.parse::<usize>().is_ok() => source.trim(),
        _ => line,
    }
}

/// A changed file as the diff shows it after the change: each shown line at
/// its own number, lines the diff does not show left empty.
fn new_side(files: &[crate::project::diff::FileDiff], path: &str) -> Option<String> {
    let file = files.iter().find(|f| f.path == path)?;
    let mut lines: Vec<&str> = Vec::new();
    for hunk in &file.hunks {
        let mut at = hunk.start.max(1) as usize;
        for line in hunk.text.lines().skip_while(|l| !l.starts_with("@@")).skip(1) {
            let (Some(' ' | '+'), rest) = (line.chars().next(), line.get(1..).unwrap_or_default()) else { continue };
            if lines.len() < at {
                lines.resize(at, "");
            }
            lines[at - 1] = rest;
            at += 1;
        }
    }
    Some(lines.join("\n"))
}

fn render(report: &Report, dropped: &[String]) -> String {
    let mut lines: Vec<String> = report
        .findings
        .iter()
        .map(|f| {
            format!(
                "- **bug** `{}:{}` — {}\n  Scenario: {}\n  Fix: {}",
                f.path,
                f.line,
                f.problem.trim(),
                f.scenario.trim(),
                f.fix.trim()
            )
        })
        .collect();
    if lines.is_empty() {
        lines.push("No confirmed findings.".into());
    }
    if !report.needs.is_empty() {
        lines.push(format!(
            "Not verified (the source was not at hand): {}.",
            report.needs.iter().map(super::review_context::Need::shown).collect::<Vec<_>>().join("; ")
        ));
    }
    if !dropped.is_empty() {
        lines.push(format!("{} candidate finding(s) dropped: their citations did not hold.", dropped.len()));
    }
    lines.push(if report.needs.is_empty() { "Outcome: done" } else { "Outcome: stuck" }.into());
    lines.join("\n\n")
}

/// What a review of named code covered, against what it was to cover, said in its report: `None` when no
/// code was named (a diff's review covers its diff).
fn coverage(expected: &[String], reviewed: &std::collections::BTreeSet<String>) -> Option<String> {
    if expected.is_empty() {
        return None;
    }
    let left: Vec<&str> = expected.iter().filter(|p| !reviewed.contains(*p)).map(String::as_str).collect();
    let done = expected.len() - left.len();
    let mut line = format!("Coverage: reviewed {done} of the {} files the request names.", expected.len());
    if !left.is_empty() {
        let shown: Vec<&str> = left.iter().take(30).copied().collect();
        line.push_str(&format!(" Not reviewed: {}", shown.join(", ")));
        if left.len() > shown.len() {
            line.push_str(&format!(" and {} more", left.len() - shown.len()));
        }
        line.push('.');
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    #[test]
    fn coverage_is_said_against_what_was_to_be_covered() {
        let expected: Vec<String> = ["a.rs", "b.rs", "big.rs"].map(String::from).to_vec();
        let reviewed = ["a.rs", "b.rs"].map(String::from).into_iter().collect();
        assert_eq!(
            super::coverage(&expected, &reviewed).unwrap(),
            "Coverage: reviewed 2 of the 3 files the request names. Not reviewed: big.rs."
        );
        assert_eq!(super::coverage(&[], &reviewed), None, "a diff's review covers its diff");
    }

    use super::explicit_no_findings;

    #[test]
    fn only_an_explicit_completed_empty_draft_has_no_candidates() {
        assert!(explicit_no_findings("No findings.\n\nOutcome: done"));
        for text in [
            "",
            "Outcome: done",
            "No findings.",
            "No findings. Need: helper",
            "No findings.\nOutcome: done\nBut check a.rs:1",
        ] {
            assert!(!explicit_no_findings(text), "{text}");
        }
    }

    #[test]
    fn a_diff_alone_gives_each_shown_line_its_own_number() {
        let file = crate::project::diff::FileDiff {
            path: "a.py".into(),
            header: String::new(),
            hunks: vec![crate::project::diff::Hunk {
                start: 3,
                len: 3,
                text: "@@ -3,3 +3,3 @@\n keep\n-old\n+new\n tail\n".into(),
            }],
        };
        let text = super::new_side(&[file], "a.py").unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>(), ["", "", "keep", "new", "tail"]);
    }

    #[test]
    fn automatic_json_reports_use_the_same_closed_schema_and_completion_requirement() {
        use crate::model::Reply;
        let valid = r#"{"name":"review_report","args":{"findings":[],"needs":[]}}"#;
        assert!(super::parse(&Reply { content: valid.into(), ..Reply::default() }).is_ok());
        for content in [
            r#"{"name":"shell","args":{"findings":[],"needs":[]}}"#,
            r#"{"name":"review_report","args":{"findings":[],"needs":[],"extra":true}}"#,
            r#"{"name":"review_report","args":{"findings":[]}}"#,
            r#"{"name":"review_report","args":{"findings":[],"needs":[]},"extra":true}"#,
            "No findings.",
        ] {
            assert!(super::parse(&Reply { content: content.into(), ..Reply::default() }).is_err());
        }
        assert!(
            super::parse(&Reply { content: valid.into(), finish: Some("length".into()), ..Reply::default() }).is_err()
        );
    }
}
