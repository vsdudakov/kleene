//! A review draft is a proposal. Only a structured, source-checked report is public.
use crate::engine::{Engine, Run, Stop};
use crate::events::Event;
use crate::model::{Effort, Reply, Request};
use crate::tools::ToolView;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Report {
    findings: Vec<Finding>,
    /// Exact symbols or path:line ranges needed before judging a candidate.
    needs: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Finding {
    path: String,
    line: usize,
    problem: String,
    scenario: String,
    fix: String,
    /// Verbatim source at `line`, checked by the harness, not a model assertion.
    evidence: String,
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
        let draft = run.conversation.last_answer().unwrap_or_default();
        let mut messages = vec![
            json!({"role":"system", "content": include_str!("../../../prompts/review-report.md")}),
            json!({"role":"user", "content": json!({"request":run.task, "evidence":evidence, "untrusted_draft":draft}).to_string()}),
        ];
        let tools = json!([{"type":"function","function":{
            "name":"review_report", "description":"Submit only supported findings, or request missing evidence.",
            "parameters":schemars::schema_for!(Report)
        }}]);
        for attempt in 0..2 {
            let reply = self.ask_once(
                &Request {
                    messages: &messages,
                    tools: &tools,
                    effort: if attempt == 0 { Effort::High } else { Effort::None },
                    max_tokens: if attempt == 0 { 8192 } else { 4096 },
                    require_tool: true,
                },
                run,
            )?;
            if reply.interrupted || self.interrupt.is_raised() {
                return Err(Stop::Cancelled);
            }
            match parse(&reply).and_then(|report| validate(report, &self.config.root, run, &messages[1])) {
                Ok(report) if !report.needs.is_empty() => {
                    if run.facts.counter("tries") >= 2 {
                        return Err(Stop::Stuck("Review remains incomplete: evidence required to confirm findings is missing.".into()));
                    }
                    let text = report.needs.iter().map(|need| format!("Need: {need}")).collect::<Vec<_>>().join("\n");
                    run.conversation.push_reply(&Reply { content: text, ..Reply::default() });
                    run.facts.set("model.needs");
                    self.emit(run, Event::ToolFinished { title:"Check review".into(), ok:true,
                        view:ToolView::Summary("Additional evidence required before reporting findings".into()) });
                    return Ok(());
                }
                Ok(report) => {
                    let text = render(&report);
                    let count = report.findings.len();
                    run.review_report = Some(text.clone());
                    run.facts.set("review.reported");
                    run.conversation.push_reply(&Reply { content:text.clone(), ..Reply::default() });
                    self.emit(run, Event::ToolFinished { title:"Check review".into(), ok:true,
                        view:ToolView::Summary(format!("{count} findings retained; source citations checked")) });
                    self.emit(run, Event::Answer { text });
                    return Ok(());
                }
                Err(error) if attempt == 0 => messages.push(json!({"role":"user","content":format!(
                    "The report was rejected: {error}. Repair this proposal using the source already supplied: {}. Preliminary analysis (untrusted, verify against source): {}. Return one review_report call. If needs is nonempty, findings must be empty. Do not invent evidence or remove a real finding just to pass validation.",
                    reply.tool_calls.first().map_or_else(|| reply.content.chars().take(8000).collect::<String>(), |c| c.arguments.chars().take(8000).collect()),
                    reply.reasoning.chars().take(24000).collect::<String>()
                )})),
                Err(error) => return Err(Stop::Stuck(format!("Review report was not accepted: {error}"))),
            }
        }
        unreachable!("bounded review validation returns")
    }
}

fn parse(reply: &Reply) -> Result<Report, String> {
    if reply.finish.as_deref() == Some("length") {
        return Err("report reached the output limit".into());
    }
    let [call] = reply.tool_calls.as_slice() else {
        return Err("expected one review_report call".into());
    };
    if call.name != "review_report" {
        return Err("unexpected tool".into());
    }
    serde_json::from_str(&call.arguments).map_err(|e| format!("invalid report schema: {e}"))
}

fn validate(mut report: Report, root: &std::path::Path, run: &Run<'_>, evidence: &Value) -> Result<Report, String> {
    if report.findings.len() > 12 || report.needs.len() > 4 {
        return Err("too many findings or evidence requests".into());
    }
    if !report.needs.is_empty() && !report.findings.is_empty() {
        return Err("request evidence before reporting findings".into());
    }
    if report.needs.iter().any(|n| n.trim().is_empty() || n.len() > 250 || n.contains(['\n', '\r'])) {
        return Err("each evidence request must name one symbol or path range".into());
    }
    let shown = evidence["content"].as_str().unwrap_or_default();
    // Decode the envelope before looking for source lines: JSON escapes must
    // not interfere with comparisons to actual source text.
    let payload: Value = serde_json::from_str(shown).map_err(|e| e.to_string())?;
    let source = payload["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for finding in &mut report.findings {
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
        let text = std::fs::read_to_string(full).map_err(|e| e.to_string())?;
        let lines: Vec<_> = text.lines().collect();
        if finding.line > lines.len() {
            return Err("cited line does not exist".into());
        }
        let excerpt: Vec<_> = finding
            .evidence
            .trim()
            .lines()
            .map(|line| {
                let raw = line.trim();
                // A literal expression such as `12 | 0` is source too.
                if lines.iter().any(|source| source.trim() == raw) { raw } else { source_line(raw) }
            })
            .collect();
        if excerpt.is_empty()
            || excerpt.len() > 5
            || finding.evidence.len() > 1500
            || excerpt.iter().all(|l| l.is_empty())
        {
            return Err("evidence must be a verbatim source excerpt of one to five lines".into());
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
        for at in anchor..anchor + excerpt.len() {
            let line = lines[at - 1];
            let in_diff = run.diff.iter().any(|d| {
                d.path == path
                    && d.hunks.iter().any(|h| (h.start..h.start.saturating_add(h.len)).contains(&(at as u64)))
            });
            let numbered = format!("{at} | {line}");
            let in_context = shown_in_file(&source, &path, &numbered);
            if !in_diff && !in_context {
                return Err(format!("{path}:{at} was not shown"));
            }
        }
    }
    Ok(report)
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

fn shown_in_file(source: &str, path: &str, numbered: &str) -> bool {
    let mut matching_file = false;
    source.lines().any(|line| {
        if let Some(header) = line.strip_prefix("### ") {
            matching_file =
                header.strip_prefix(path).is_some_and(|tail| tail.is_empty() || tail.starts_with([':', ' ', ',']));
        }
        matching_file && line.trim_start() == numbered
    })
}

fn render(report: &Report) -> String {
    if report.findings.is_empty() {
        return "No confirmed findings.\n\nOutcome: done".into();
    }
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
    lines.push("Outcome: done".into());
    lines.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::shown_in_file;

    #[test]
    fn a_numbered_line_from_another_file_is_not_citation_evidence() {
        let source = "### a.rs:1\n1 | first\n### a.rs.bak:2\n2 | identical\n### b.rs (whole file)\n2 | identical";
        assert!(shown_in_file(source, "a.rs", "1 | first"));
        assert!(!shown_in_file(source, "a.rs", "2 | identical"));
        assert!(shown_in_file(source, "b.rs", "2 | identical"));
    }
}
