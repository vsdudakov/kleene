//! A large change reviewed a file at a time: each changed file gets its own
//! short review (its diff and the code it touches), a few at once; the
//! candidates are put together into one draft that the audit then checks.
use super::diff;
use super::review::needs_of;
use crate::engine::{Engine, Run, Stop};
use crate::events::{Answer, Event, Status};
use crate::model::{Effort, Reply, Request};
use crate::split::{Access, Unit};
use crate::tools::ToolView;
use serde_json::{Value, json};

/// File reviews run at once: the local server serves many streams in parallel.
const AT_ONCE: usize = 24;

impl Engine<'_> {
    pub(super) fn review_files(&mut self, run: &mut Run<'_>) -> Result<(), Stop> {
        if self.unit.is_none() && run.no_source.is_none() && self.config.split.enabled && self.review_agents(run)? {
            return Ok(());
        }
        let files: Vec<diff::FileDiff> = run.all_diff.iter().filter(|f| !f.hunks.is_empty()).cloned().collect();
        let names: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        let system =
            run.conversation.messages().first().cloned().unwrap_or_else(|| json!({"role":"system","content":""}));
        let room = self.source_chars();
        let prompt_budget = self.review_prompt_budget()?;
        let prompts: Vec<Vec<Value>> = files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let others: Vec<&str> = names.iter().copied().filter(|n| *n != file.path).collect();
                let (context, _) = self.context_of(std::slice::from_ref(file), room / 2);
                let rules = self.instructions_for(run, &[file.path.as_str()]);
                let text = format!(
                    "Current workflow step: review/file.\nInputs: the assigned diff and numbered dependency context below.\nAction: review only this file; do not expand finding scope to siblings.\nRequired output: a concise candidate draft, No findings, or exact Need: requests for missing evidence. No tools are available in this step; the host can reopen reading.\n\nTask: {}\n\nThis change touches {} files; review only `{}` here (part {} of {}). The other changed files, reviewed separately: {}.\n\n```diff\n{}```{}{rules}",
                    run.task,
                    files.len(),
                    file.path,
                    i + 1,
                    files.len(),
                    others.join(", "),
                    diff::render(std::slice::from_ref(file)),
                    context.unwrap_or_default()
                );
                let mut conversation = crate::conversation::Conversation::new(system["content"].as_str().unwrap_or_default());
                let mut remaining = prompt_budget.prompt_tokens().saturating_sub(crate::budget::estimate_tokens(&text) + conversation.estimate_tokens() + 2048) * 3;
                let mut evidence = super::review_context::ReviewContext::default();
                if run.no_source.is_none() && !file.hunks.iter().all(|h| h.len == 0) {
                    evidence.supply(&mut conversation, &self.config.root, &file.path, 1, None, &mut remaining).map_err(Stop::Stuck)?;
                    self.supply_review_dependencies(std::slice::from_ref(&file.path), &mut evidence, &mut conversation, &mut remaining)?;
                }
                conversation.push_user(&text);
                if conversation.estimate_tokens() > prompt_budget.prompt_tokens() {
                    return Err(Stop::Stuck(format!("Review context for {} exceeds the prompt budget; split the scope", file.path)));
                }
                Ok(conversation.messages().to_vec())
            })
            .collect::<Result<_, Stop>>()?;
        let no_tools = json!([]);
        let no_tools = &no_tools;
        for path in &names {
            run.context.saw(path);
            self.emit(run, Event::ToolStarted { title: format!("Review({path})") });
        }
        let model = self.model;
        let interrupt = self.interrupt;
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut found: Vec<Option<String>> = vec![None; prompts.len()];
        let mut failed = None;
        let mut unfinished = Vec::new();
        let mut needs = Vec::new();
        let mut reviewed = Vec::new();
        std::thread::scope(|scope| {
            let (done, results) = std::sync::mpsc::channel();
            // A pool, not batches: a file that takes long holds up no other.
            for _ in 0..AT_ONCE.min(prompts.len()) {
                let done = done.clone();
                let (prompts, next) = (&prompts, &next);
                scope.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if i >= prompts.len() || interrupt.is_raised() {
                            break;
                        }
                        let started = std::time::Instant::now();
                        let request = Request {
                            messages: &prompts[i],
                            tools: no_tools,
                            effort: Effort::High,
                            max_tokens: 8192,
                            require_tool: false,
                            schema: None,
                        };
                        let reply = model.complete(&request, interrupt, &mut |_| {});
                        if done.send((i, reply, started.elapsed())).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(done);
            for (i, reply, took) in results {
                let reply = match reply {
                    Ok(reply) => reply,
                    Err(e) => {
                        failed.get_or_insert(e.to_string());
                        continue;
                    }
                };
                self.count_reply(run, &reply, took);
                if interrupt.is_raised() {
                    // (Stopped by the person: an agent's answer cut short is no failed review, and is not
                    // shown as one, file after file.)
                    continue;
                }
                if reply.interrupted
                    || reply.finish.as_deref() == Some("length")
                    || reply.content.lines().all(|line| line.trim().is_empty() || line.trim().starts_with("Outcome:"))
                    || !reply.tool_calls.is_empty()
                {
                    unfinished.push(names[i].to_string());
                    self.emit(
                        run,
                        Event::ToolFinished {
                            title: format!("Review({})", names[i]),
                            ok: false,
                            view: ToolView::Summary("incomplete review or missing evidence".into()),
                        },
                    );
                    continue;
                }
                needs.extend(needs_of(&reply.content));
                let candidates = candidates_of(&reply.content);
                let summary = match candidates.matches("**").count() / 2 {
                    0 => "no candidates".to_string(),
                    n => format!("{n} candidate(s)"),
                };
                let title = format!("Review({})", names[i]);
                self.emit(run, Event::ToolFinished { title, ok: true, view: ToolView::Summary(summary) });
                found[i] = Some(candidates);
                reviewed.push(names[i].to_string());
            }
        });
        if interrupt.is_raised() {
            return Err(Stop::Cancelled);
        }
        if let Some(error) = failed {
            return Err(Stop::Failed(error));
        }
        run.reviewed = reviewed.into_iter().collect();
        if !unfinished.is_empty() {
            return Err(Stop::Stuck(format!("Review incomplete for: {}", unfinished.join(", "))));
        }
        let drafts: Vec<String> = found.into_iter().flatten().filter(|c| !c.is_empty()).collect();
        if !needs.is_empty() {
            run.facts.set("model.needs");
            run.conversation.push_reply(&Reply {
                content: format!(
                    "{}\n{}",
                    drafts.join("\n\n"),
                    needs.iter().map(|n| format!("Need: {n}")).collect::<Vec<_>>().join("\n")
                ),
                ..Reply::default()
            });
            return Ok(());
        }
        let draft = if drafts.is_empty() {
            "No findings.\nOutcome: done".to_string()
        } else {
            format!("{}\n\nOutcome: done", drafts.join("\n\n"))
        };
        run.conversation.push_reply(&Reply { content: draft, ..Reply::default() });
        Ok(())
    }

    /// One agent per changed file, each a whole review of its file (it reads
    /// more code if it needs, and checks its own citations); their reports
    /// put together are the review. `false` when no agents can run them.
    fn review_agents(&mut self, run: &mut Run<'_>) -> Result<bool, Stop> {
        let (docs, code): (Vec<_>, Vec<_>) =
            run.all_diff.iter().filter(|f| !f.hunks.is_empty()).cloned().partition(|f| is_prose(&f.path));
        if code.is_empty() {
            return Ok(false);
        }
        // (Too few for agents of their own: each file is one short call instead, and one conversation
        // checks them all. Unless they do not fit one: then each has an agent, however few they are.)
        let sizes: Vec<(String, usize)> = code
            .iter()
            .map(|f| {
                let size = std::fs::metadata(self.config.root.join(&f.path)).map_or(0, |m| m.len());
                (f.path.clone(), usize::try_from(size).unwrap_or(usize::MAX))
            })
            .collect();
        let bytes: usize = sizes.iter().map(|(_, size)| size).sum();
        let room = self.review_prompt_budget()?.prompt_tokens();
        let fits = crate::split::one_conversation_holds(bytes, room);
        if fits && !crate::split::worth_agents(self.model.name(), code.len(), true) {
            return Ok(false);
        }
        let paths = code.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        let graph =
            crate::split::graph::Graph::review(&self.config.root, &paths, &code, self.index, &self.config.languages);
        // (One file each for a served model; neighbours together for an agent, which holds them in one
        // conversation and is a program that reads the project again for every unit.)
        let units: Vec<Unit> = crate::split::review_groups(self.model.name(), &sizes, room)
            .into_iter()
            .map(|files| Unit {
                access: Access::Read,
                name: match files.as_slice() {
                    [one] => format!("review: {one}"),
                    [first, ..] => format!("review: {first} +{}", files.len() - 1),
                    [] => "review".into(),
                },
                flow: "review".into(),
                task: format!("{}\nFiles: {}", run.task, files.join(", ")),
                read_files: graph.review_context(&files).into_iter().collect(),
                files,
                root: Some(self.config.root.clone()),
                ..Unit::default()
            })
            .collect();
        run.next_id += 1;
        let id = run.next_id;
        self.emit(run, Event::Delegated { id, units: units.clone() });
        self.emit(run, Event::UnitsWaiting { count: units.len() });
        let Answer::Results { results } = self.io.answer(id) else { return Ok(false) };
        if results.len() != units.len() {
            return Err(Stop::Stuck("Review did not return a result for every assigned file".into()));
        }
        let mut reports = Vec::new();
        let mut unfinished = Vec::new();
        run.reviewed.clear();
        for (unit, r) in units.iter().zip(&results) {
            run.stats.model_calls += r.stats.model_calls;
            run.stats.tool_calls += r.stats.tool_calls;
            run.stats.tokens_sent += r.stats.tokens_sent;
            run.stats.tokens_received += r.stats.tokens_received;
            if r.status == Status::Done && !r.answer.trim().is_empty() {
                reports.push(r.answer.clone());
                run.reviewed.extend(unit.files.iter().cloned());
            } else {
                unfinished.push(format!(
                    "{} ({})",
                    unit.files.join(", "),
                    r.reason.as_deref().unwrap_or("did not finish")
                ));
            }
        }
        let mut text = merged_report(&reports);
        if !docs.is_empty() {
            let names: Vec<&str> = docs.iter().map(|f| f.path.as_str()).collect();
            text = text.replacen(
                "\n\nOutcome: done",
                &format!("\n\nDocumentation not reviewed: {}.\n\nOutcome: done", names.join(", ")),
                1,
            );
        }
        // A review is complete only when every file's review finished. The
        // reports of the files that were reviewed are still the person's:
        // they are shown with the unreviewed files named, and the run stops
        // without counting as a completed review.
        if !unfinished.is_empty() {
            let reason = format!("Review incomplete: {}", unfinished.join("; "));
            if !reports.is_empty() {
                let partial = text.replacen("\n\nOutcome: done", "", 1);
                let partial = format!(
                    "{partial}\n\nNot reviewed (the review of these files did not finish): {}.",
                    unfinished.join("; ")
                );
                run.review_report = Some(partial.clone());
                self.emit(run, Event::Answer { text: partial });
            }
            return Err(Stop::Stuck(reason));
        }
        let summary = format!("{} files reviewed", units.iter().map(|u| u.files.len()).sum::<usize>());
        self.publish(run, text, summary);
        Ok(true)
    }

    fn count_reply(&mut self, run: &mut Run<'_>, reply: &Reply, took: std::time::Duration) {
        run.log.record(
            "reply",
            &json!({"finish": reply.finish, "content": reply.content, "reasoning_chars": reply.reasoning.len()}),
        );
        run.stats.model_calls += 1;
        run.facts.count("turns", 1);
        let usage = reply.usage.unwrap_or_default();
        run.stats.tokens_sent += usage.prompt;
        run.stats.tokens_received += usage.completion;
        if !reply.reasoning.trim().is_empty() {
            self.emit(run, Event::Thought { text: reply.reasoning.trim().to_string(), seconds: took.as_secs_f64() });
        }
    }
}

/// Prose (documentation, notes): reviewed for code defects, it only costs time.
/// Prose, and data kept beside the code (what tests read, snapshots, lock files): not code to review. A
/// test's 3 MB of reference JSON was given an agent of its own, which stopped at once, and the whole
/// review was "not done" for it.
fn is_prose(path: &str) -> bool {
    let lower = path.to_lowercase();
    let data = ["testdata/", "fixtures/", "snapshots/", "__snapshots__/"]
        .iter()
        .any(|folder| lower.starts_with(folder) || lower.contains(&format!("/{folder}")))
        && ![".rs", ".py", ".js", ".ts", ".tsx", ".jsx", ".go", ".java", ".kt", ".rb"]
            .iter()
            .any(|e| lower.ends_with(e));
    data || [
        ".md",
        ".mdx",
        ".rst",
        ".txt",
        ".adoc",
        ".lock",
        "-lock.json",
        ".snap",
        ".csv",
        ".tsv",
        ".jsonl",
        ".min.js",
    ]
    .iter()
    .any(|e| lower.ends_with(e))
}

/// The files' checked reports as one: findings in order of severity, one per
/// place, and every "not verified" note.
fn merged_report(reports: &[String]) -> String {
    let note = |l: &str| l.starts_with("Not verified") || l.contains("candidate finding(s) dropped");
    let mut notes: Vec<&str> = Vec::new();
    let mut findings = Vec::new();
    for report in reports {
        let mut kept = Vec::new();
        for line in report.lines() {
            if note(line.trim()) {
                notes.push(line.trim());
            } else if line.trim() != "No confirmed findings." {
                kept.push(line);
            }
        }
        findings.push(kept.join("\n"));
    }
    let merged = crate::split::merge_reviews(&findings);
    let head = if merged == "No findings." {
        "No confirmed findings.".to_string()
    } else {
        merged.replace("\n- **", "\n\n- **")
    };
    notes.dedup();
    let mut parts = vec![head];
    parts.extend(notes.into_iter().map(String::from));
    parts.push("Outcome: done".into());
    parts.join("\n\n")
}

/// A file review's candidate findings: its answer without the outcome, the
/// requests for more code, or a plain "no findings".
fn candidates_of(answer: &str) -> String {
    let needs = needs_of(answer);
    let kept: Vec<&str> = answer
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.starts_with("Outcome:") && !t.starts_with("Need:")
        })
        .collect();
    let text = kept.join("\n").trim().to_string();
    let none = text.is_empty() || text.trim_end_matches('.').eq_ignore_ascii_case("no findings");
    match (none, needs.is_empty()) {
        (true, _) => String::new(),
        (false, true) => text,
        (false, false) => format!("{text}\n(Not verified, would need: {})", needs.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_kept_beside_the_code_is_not_code_to_review() {
        for data in [
            "src/voice/text/testdata/ref-text.json",
            "Cargo.lock",
            "web/package-lock.json",
            "tests/__snapshots__/a.snap",
        ] {
            assert!(super::is_prose(data), "{data}");
        }
        for code in ["bench/fixtures/rust/src/lib.rs", "package.json", "Cargo.toml", "src/data.rs", "tsconfig.json"] {
            assert!(!super::is_prose(code), "{code}");
        }
    }

    use super::candidates_of;

    #[test]
    fn file_reports_merge_into_one_with_their_notes() {
        let a = "- **bug** `a.rs:3` — wrong sign.\n  Scenario: x\n  Fix: y\n\nNot verified (would need: `f`).\n\nOutcome: done";
        let b = "No confirmed findings.\n\nOutcome: done";
        let merged = super::merged_report(&[a.into(), b.into()]);
        assert_eq!(
            merged,
            "- **bug** `a.rs:3` — wrong sign.\n  Scenario: x\n  Fix: y\n\nNot verified (would need: `f`).\n\nOutcome: done"
        );
        assert_eq!(super::merged_report(&[b.into(), b.into()]), "No confirmed findings.\n\nOutcome: done");
    }

    #[test]
    fn a_file_review_keeps_its_findings_and_drops_the_rest() {
        assert_eq!(candidates_of("No findings.\nOutcome: done"), "");
        assert_eq!(candidates_of("Need: foo"), "");
        let found = candidates_of("- **bug** `a.rs:3` — wrong sign.\nOutcome: done");
        assert_eq!(found, "- **bug** `a.rs:3` — wrong sign.");
    }
}
